//! The types of `Yield[Y, I]` that a program needs before the sets are solved (`[fn.for]`,
//! `[api.std.generator]`).
//!
//! The R of an expression is computed after its types (`body/effects.rs`), but what a `for` binds, or
//! what `next` returns, is used by the code after it, whose types depend on it (a field access).
//! So two things are decided while types are inferred:
//!
//! - the input of a `yield`, from the declared R of the function it is in: the uses clause, or the
//!   type of the parameter that an anonymous function is passed to ([`BodyInfer::yield_input`]);
//! - the `Yield` of a parameter that takes the body of a generator, from what the argument yields
//!   ([`BodyInfer::fix_yield_of`]).
//!
//! Both only decide type variables. Whether the R is contained in the declared one is checked with
//! the other sets, and an input that nothing decides is `()`
//! ([`BodyInfer::default_yield_inputs`]).

use emela_resolve::hir::{BinaryOp, DefId, DefKind, ExprId, ExprKind, LocalKind, Res, Stmt};
use rustc_hash::{FxHashMap, FxHashSet};

use super::BodyInfer;
use crate::infer::SetKind;
use crate::ty::{Row, RowVar, Tag, Ty};

/// What a search for the yields of an expression has seen.
struct Search {
    yield_: DefId,
    /// The set variables of the R of anonymous functions and local fns, with their bodies.
    bodies: FxHashMap<RowVar, ExprId>,
    /// What is contained in each set variable, from the constraints so far.
    lowers: FxHashMap<RowVar, Vec<Row>>,
    seen: FxHashSet<RowVar>,
    seen_exprs: FxHashSet<ExprId>,
    found: Vec<Tag>,
}

impl BodyInfer<'_> {
    pub(super) fn yield_def(&self) -> Option<DefId> {
        self.program.std_def("Generator", "Yield")
    }

    /// The `Yield` of a declared R, if it has exactly one.
    pub(super) fn declared_yield(&self, uses: &Row) -> Option<Tag> {
        let mut tags = uses.effect_tags().peekable();
        tags.peek()?;
        let yield_ = self.yield_def()?;
        let mut tags = tags.filter(|t| t.def == yield_ && t.args.len() == 2);
        let tag = tags.next()?.clone();
        tags.next().is_none().then_some(tag)
    }

    /// The type of the input of a `yield` written here, if the function around it declares it.
    pub(super) fn yield_input(&self, effect: DefId) -> Option<Ty> {
        let tag = self.yields.last()?.as_ref()?;
        (tag.def == effect).then(|| tag.args[1].clone())
    }

    /// After `arg` was checked against the parameter type `param`: when the R of `param` has a `Yield`
    /// whose types are not known, decides them by what `arg` yields.
    pub(super) fn fix_yield_of(&mut self, arg: ExprId, param: &Ty) {
        let Ty::Fn(f) = self.ctx.shallow_resolve(param) else {
            return;
        };
        let Some(wanted) = self.declared_yield(&f.uses) else {
            return;
        };
        if !wanted.args.iter().any(|a| self.has_unknown(a)) {
            return;
        }
        let mut search = Search {
            yield_: wanted.def,
            bodies: self.function_bodies(),
            lowers: self.ctx.lower_effects(),
            seen: FxHashSet::default(),
            seen_exprs: FxHashSet::default(),
            found: Vec::new(),
        };
        if let ExprKind::Lambda { body, .. } = &self.program.exprs[arg].kind {
            self.yields_in(*body, &mut search);
        } else if let Some(ty) = self.exprs.get(arg).cloned()
            && let Ty::Fn(f) = self.ctx.shallow_resolve(&ty)
        {
            self.yields_of_row(&f.uses, &mut search);
        }
        let saved = self.ctx.origin();
        self.ctx
            .set_origin(Some(self.program.exprs[arg].span), self.current);
        for tag in search.found {
            // One that differs is reported when the sets are checked.
            self.ctx.same_tag(&wanted, &tag);
        }
        self.ctx.set_origin(saved.0, saved.1);
    }

    /// Decides the inputs that are still unknown by the declared sets that contain them: a closure
    /// that yields and is called in a function with a uses clause. Returns whether there was one.
    pub(super) fn declared_yield_inputs(&mut self) -> bool {
        let Some(yield_) = self.yield_def() else {
            return false;
        };
        let mut changed = false;
        for (sub, sup) in self.ctx.effect_subsets() {
            let sup = self.ctx.resolve_row(&sup);
            let Some(declared) = self.declared_yield(&sup) else {
                continue;
            };
            for tag in self.ctx.resolve_row(&sub).effect_tags() {
                if tag.def == yield_
                    && tag.args.len() == 2
                    && matches!(self.ctx.shallow_resolve(&tag.args[1]), Ty::Var(_))
                    && self.ctx.resolve(&tag.args[1]) != self.ctx.resolve(&declared.args[1])
                {
                    changed |= self.ctx.same_tag(&declared, tag);
                }
            }
        }
        changed
    }

    fn has_unknown(&mut self, ty: &Ty) -> bool {
        let mut unknown = false;
        self.ctx
            .resolve(ty)
            .visit(&mut |t| unknown |= matches!(t, Ty::Var(_)));
        unknown
    }

    fn function_bodies(&self) -> FxHashMap<RowVar, ExprId> {
        let mut bodies = FxHashMap::default();
        for (expr, &(_, uses)) in self.lambda_rows.iter() {
            if let ExprKind::Lambda { body, .. } = &self.program.exprs[expr].kind {
                bodies.insert(uses, *body);
            }
        }
        for (_, info) in self.local_fns.iter() {
            if !info.uses_written {
                bodies.extend(info.uses.vars().map(|v| (v, info.body)));
            }
        }
        bodies
    }

    /// The `Yield`s of the R of `expr`, which is known only in part here.
    fn yields_in(&mut self, expr: ExprId, search: &mut Search) {
        if !search.seen_exprs.insert(expr) {
            return;
        }
        let program = self.program;
        match &program.exprs[expr].kind {
            ExprKind::Use {
                effect: Res::Def(effect),
                ..
            } if *effect == search.yield_ => {
                if let Some(Ty::Cap(tags, _)) = self.exprs.get(expr) {
                    search.found.extend(tags.iter().cloned());
                }
            }
            // Passed to a parameter, whose function calls it. What a parameter with a `Yield` takes
            // yields for another generator.
            ExprKind::Lambda { body, .. } => {
                if self.passed_lambdas.get(expr) == Some(&false) {
                    self.yields_in(*body, search);
                }
            }
            ExprKind::Block(block) => {
                for stmt in &block.stmts {
                    if let Stmt::LocalFn(f) = stmt
                        && program.locals[f.local].kind == LocalKind::Loop
                    {
                        self.yields_in(f.body, search);
                    }
                }
            }
            ExprKind::Call { callee, .. } => {
                let uses = self.callee_uses(*callee);
                self.yields_of_row(&uses, search);
            }
            ExprKind::Binary {
                op: BinaryOp::Pipe,
                rhs,
                ..
            } if !matches!(program.exprs[*rhs].kind, ExprKind::Call { .. }) => {
                let uses = self.callee_uses(*rhs);
                self.yields_of_row(&uses, search);
            }
            ExprKind::With { handlers, .. } => {
                for item in handlers {
                    if let Res::Def(handler) = item.res
                        && program.defs[handler].kind == DefKind::Handler
                    {
                        let deps = self.handler_deps(handler);
                        self.yields_of_row(&deps, search);
                    }
                }
            }
            _ => {}
        }
        for e in self.sub_exprs(expr) {
            self.yields_in(e, search);
        }
    }

    fn yields_of_row(&mut self, row: &Row, search: &mut Search) {
        let row = self.ctx.resolve_row(row);
        let yield_ = search.yield_;
        search
            .found
            .extend(row.effect_tags().filter(|t| t.def == yield_).cloned());
        for v in row.vars() {
            if !search.seen.insert(v) {
                continue;
            }
            if let Some(&body) = search.bodies.get(&v) {
                self.yields_in(body, search);
            }
            for lower in search.lowers.get(&v).cloned().unwrap_or_default() {
                self.yields_of_row(&lower, search);
            }
        }
    }
}

impl crate::infer::InferCtx {
    /// The inclusion constraints between effect sets so far.
    fn effect_subsets(&self) -> Vec<(Row, Row)> {
        self.subsets()
            .iter()
            .filter(|c| c.kind == SetKind::Effects)
            .map(|c| (c.sub.clone(), c.sup.clone()))
            .collect()
    }

    fn lower_effects(&self) -> FxHashMap<RowVar, Vec<Row>> {
        let mut lowers: FxHashMap<RowVar, Vec<Row>> = FxHashMap::default();
        for c in self.subsets() {
            if c.kind == SetKind::Effects {
                for v in c.sup.vars() {
                    lowers.entry(v).or_default().push(c.sub.clone());
                }
            }
        }
        lowers
    }
}
