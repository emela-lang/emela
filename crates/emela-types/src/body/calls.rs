//! Calls of functions, constructors and capability operations.

use emela_resolve::hir::{Arg, DefId, DefKind, ExprId, ExprKind, LocalKind, Program, Res, Span};
use smol_str::SmolStr;

use super::args::Callee;
use super::{BodyInfer, fn_parts, methods};
use crate::FnTy;
use crate::decl::signature::param_labels;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::ty::{Row, RowElem, Ty};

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
        // A fn of the same group without a declared type has no signature yet; its labels are
        // those of its declaration.
        let own_labels = match &program.exprs[callee].kind {
            ExprKind::Path(Res::Def(def)) if sigs.get(*def).is_none() => {
                fn_parts(program, *def).map(|p| param_labels(program, p.params))
            }
            _ => None,
        };
        let (callee_name, labels) = match (&program.exprs[callee].kind, &local_labels) {
            (ExprKind::Path(Res::Def(def)), _) => (
                Some(&program.defs[*def].name),
                (sigs.get(*def).map(|sig| sig.labels.as_slice())).or(own_labels.as_deref()),
            ),
            (_, Some((name, labels))) => (Some(*name), Some(labels.as_slice())),
            _ => (None, None),
        };
        // A handler member is opened by calling it (`Files.Open(p)`, `fs.Open(p)`).
        self.member_callees.insert(callee);
        // `x.f(a)` may be a method call (`[type.rules]`).
        let callee_ty = match &program.exprs[callee].kind {
            // `use E(...)` and `x(...)` with an effect alias x are errors of name resolution
            // (E4410, E4404). Only the arguments are left to check.
            ExprKind::Use { .. } => {
                self.infer_expr(callee);
                Ty::Error
            }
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
        self.infer_value_call(expr, callee, callee_ty, callee_name, labels, args, span)
    }

    /// Types the call `expr` of `callee`, already inferred as `callee_ty`, that is not a method
    /// call. `callee_name` and `labels` are those of a definition or a local fn called by its name.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn infer_value_call(
        &mut self,
        expr: ExprId,
        callee: ExprId,
        callee_ty: Ty,
        callee_name: Option<&SmolStr>,
        labels: Option<&[Option<SmolStr>]>,
        args: &[Arg],
        span: Span,
    ) -> Ty {
        let program = self.program;
        let sigs = self.sigs;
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

        let f: FnTy = match self.open_callee(callee, callee_ty) {
            Ty::Fn(f) => *f,
            Ty::Error => {
                for arg in args {
                    self.infer_expr(arg.value);
                }
                return Ty::Error;
            }
            callee_ty => {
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

        let callee_def = match program.exprs[callee].kind {
            ExprKind::Path(Res::Def(def)) => Some(def),
            _ => through_cap,
        };
        self.callee = Some(match callee_def {
            Some(def) => self.called_def(def, &f.uses),
            None => self.called_value(callee, &f.uses),
        });
        let defaults = match program.exprs[callee].kind {
            ExprKind::Path(Res::Def(def)) => default_indices(program, def),
            _ => Vec::new(),
        };
        let slots = self.check_args(callee_name, labels, &f.params, &defaults, args, span);
        self.calls.insert(expr, slots);

        f.ret
    }

    /// The definition `def` as the function being called, whose R at the call is `uses`.
    pub(super) fn called_def(&self, def: DefId, uses: &Row) -> Callee {
        let kind = self.program.defs[def].kind;
        let own = match kind {
            DefKind::Ctor | DefKind::Error | DefKind::Member => None,
            _ if self.sigs.get(def).is_none() => Some(uses.clone()),
            _ => Some(without_vars(uses)),
        };
        Callee {
            uses: uses.clone(),
            own,
            op: (kind == DefKind::Op).then_some(def),
        }
    }

    /// The function value `callee` as the function being called. The R of a local fn may be
    /// written; that of any other value is known once the sets are solved.
    fn called_value(&self, callee: ExprId, uses: &Row) -> Callee {
        let written = match self.program.exprs[callee].kind {
            ExprKind::Path(Res::Local(local)) => {
                (self.local_fns.get(local)).is_some_and(|f| f.uses_written)
            }
            _ => false,
        };
        let own = if written {
            without_vars(uses)
        } else {
            uses.clone()
        };
        Callee {
            uses: uses.clone(),
            own: Some(own),
            op: None,
        }
    }

    /// The type `ty` of `callee`, resolved. A function of a quantified type takes the sets of its
    /// arguments, as a capability parameter does (`[type.rules]`): each call puts a fresh set
    /// variable in their place. The callee's type is recorded opened, so that its R names them.
    pub(super) fn open_callee(&mut self, callee: ExprId, ty: Ty) -> Ty {
        match self.ctx.shallow_resolved(ty) {
            Ty::Fn(f) if f.quantifies() => {
                let opened = Ty::Fn(f).open_quant(&mut |_, _| Row::var(self.ctx.new_row_var()));
                self.exprs.insert(callee, opened.clone());
                opened
            }
            ty => ty,
        }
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
        match &*self.ctx.shallow_resolve(ty) {
            Ty::Var(v) => self.ctx.is_int_var(*v),
            Ty::Never => false,
            Ty::Fn(f) => match f.params.as_slice() {
                [param] => match &*self.ctx.shallow_resolve(param) {
                    Ty::Var(v) => self.ctx.is_int_var(*v),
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
    /// with an unknown type, so that nothing more is reported for the same mistake: what the List
    /// leaves undetermined in the type of its elements (`[]`, `[None]`) is unknown too. A right side
    /// with an error of its own is not reported.
    fn report_for_source(&mut self, source: ExprId, ty: &Ty, args: &[Arg]) {
        let found = self.ctx.resolve_for_report(ty);
        let value = match &found {
            Ty::List(a) => undetermined_as_unknown(a),
            _ => Ty::Error,
        };
        for arg in args {
            let out = self.infer_expr(arg.value);
            if let Ty::Cap(tags, _) = self.ctx.shallow_resolved(out) {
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

/// `row` without its set variables.
fn without_vars(row: &Row) -> Row {
    let elems = row.elems().iter();
    Row::from_elems(elems.filter(|e| !matches!(e, RowElem::Var(_))).cloned())
}

/// The indices of the parameters of `def` that have a default value (`[fn.args]`).
pub(super) fn default_indices(program: &Program, def: DefId) -> Vec<usize> {
    program.defaults_of(def).iter().map(|d| d.index).collect()
}

/// The resolved type `ty` with an unknown type in place of each type variable.
fn undetermined_as_unknown(ty: &Ty) -> Ty {
    match ty {
        Ty::Var(_) => Ty::Error,
        ty => ty.map_children(undetermined_as_unknown),
    }
}
