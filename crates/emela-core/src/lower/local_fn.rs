//! Local fns (`[fn.local]`), lowered by lambda lifting.
//!
//! A local fn becomes a function of the module at its declaration. What its body refers to from
//! the enclosing scopes becomes leading parameters:
//!
//! the HIR locals of the enclosing scopes that the body refers to (its captures), in the order of
//! their first reference, and the captures of the local fns the body refers to. When the body, or a
//! local fn it refers to, passes `self` as the capability of the handler around it
//! (`[effect.handler]`), that capability follows them. The `with`s that
//! enclose the declaration provide nothing to the body: the side that calls the local fn passes
//! its R in the evidence table (`[effect.with]`).
//!
//! Its declared parameters follow, and the evidence table last when its R needs one, as for a
//! lambda. Every captured local is bound before the declaration and is immutable (`[fn.block]`),
//! so a call anywhere in the block can pass the same values: a call by name becomes a direct
//! call with them prepended, and the name used as a value becomes a lambda that makes that call.
//! A self tail call is then a direct self tail call, which `tail::loopify` turns into a loop, so
//! `[fn.loop]` holds with nothing else. A call inside the body to the enclosing function calls
//! another function, so it is never a call to itself.
//!
//! The lifted function has the type parameters of the enclosing function or handler, in the same
//! order, and is called with them as its type arguments. Its types are lowered while the enclosing
//! definition is still the current one, so type variables generalized there become the same
//! `Type::Param`s. Each copy of the enclosing function (suspending copies) lifts its own.

use std::sync::Arc;

use emela_resolve::hir::{DefId, DefKind, ExprId, ExprKind, Item, LocalFn, LocalId, Res};
use emela_types::Ty;
use rustc_hash::FxHashSet;

use super::{Call, Lowerer, Target};
use crate::ir::{Callee, Expr, FnId, Local, Origin, SetSummary, Type, TypeId};

/// A local fn lifted to a function of the module ([`Lowerer::local_fns`]).
#[derive(Debug, Clone)]
pub(super) struct Lifted {
    f: FnId,
    /// The HIR locals of the enclosing scopes whose values are passed first, in this order.
    captures: Vec<LocalId>,
    /// Whether the capability of the handler around it ([`Lowerer::self_cap`]) follows them.
    takes_self: bool,
    ty_args: Vec<TypeId>,
    call: Call,
    takes_ev: bool,
}

impl Lowerer<'_> {
    /// Lifts the local fn at its declaration ([`Lowerer::local_fns`]).
    pub(super) fn local_fn(&mut self, f: &LocalFn) {
        let types = self.types;
        let Some(ty @ Ty::Fn(fn_ty)) = types.locals.get(f.local) else {
            self.report("local function without a type", f.span);
            return;
        };
        let mut captures = Vec::new();
        self.captures(f.body, &mut captures, &mut FxHashSet::default());
        let self_cap = match &self.self_cap {
            Some((def, _)) if self.passes_self(f.body) => Some(*def),
            _ => None,
        };
        let self_cap = self_cap.and_then(|def| Some((def, self.handler_tables(def)?.1)));
        let (type_params, set_params) = self.enclosing_type_params();
        let ty_args = self.enclosing_ty_args(type_params, &set_params);
        // Called directly by its name, as a top-level fn is: it takes the table only when its R
        // needs it. Used as a value, it is wrapped in a lambda that takes it (`lifted_value`).
        let takes_ev = matches!(ty, Ty::Fn(f) if self.row_needs_ev(&f.uses));
        let call = Call {
            fails: !fn_ty.fails.is_empty(),
            suspends: self.ty_suspends(ty),
        };
        let name = self.lifted_name(&self.hir.locals[f.local].name);
        let id = self.module.declare(&name, false);
        let location = self.source_line(f.span);
        let origin = self.fn_origin.as_ref().map(|outer| {
            Arc::new(Origin {
                path: format!("{}.{}", outer.path, self.hir.locals[f.local].name),
                location,
            })
        });
        self.module.functions[id].origin = origin.clone();
        self.module.functions[id].suspends = call.suspends;
        self.local_fns.insert(
            f.local,
            Lifted {
                f: id,
                captures: captures.clone(),
                takes_self: self_cap.is_some(),
                ty_args,
                call,
                takes_ev,
            },
        );

        // The body sees the captures as the lifted function's parameters.
        let mut params = Vec::new();
        let mut outer_locals = Vec::new();
        for &l in &captures {
            let outer = self.locals[l];
            let data = &self.module.locals[outer];
            let (hint, ty) = (data.hint.clone(), data.ty);
            let p = self.module.local(&hint, ty);
            params.push(p);
            outer_locals.push((l, outer));
            self.locals.insert(l, p);
        }
        let outer_self = self.self_cap.clone();
        if let Some((def, ty)) = self_cap {
            let p = self.module.local("self", ty);
            params.push(p);
            self.self_cap = Some((def, Expr::Var(p)));
        }
        let outer_bound = std::mem::take(&mut self.bound);
        params.extend(f.sig.params.iter().map(|p| self.local(p.local)));
        let outer_ev = self.ev;
        let outer_name = std::mem::replace(&mut self.fn_name, name);
        let outer_origin = std::mem::replace(&mut self.fn_origin, origin);
        let body = if takes_ev {
            let p = self.ev_local();
            params.push(p);
            self.body_with_ev(p, f.body)
        } else {
            // An empty R needs no table: nothing in the body looks one up, and a `with` in it
            // starts from an empty one.
            self.ev = None;
            self.expr(f.body)
        };
        self.fn_name = outer_name;
        self.fn_origin = outer_origin;
        self.ev = outer_ev;
        self.bound = outer_bound;
        self.self_cap = outer_self;
        for (l, outer) in outer_locals {
            self.locals.insert(l, outer);
        }

        let ret = self.ty(&fn_ty.ret);
        self.module.define(id, params, ret, body);
        let sets = self.fn_sets(&fn_ty.fails, &fn_ty.uses);
        let func = &mut self.module.functions[id];
        func.type_params = type_params;
        func.set_params = set_params;
        func.fails = call.fails;
        func.sets = sets;
    }

    /// The local fn that `res` names, if it is one lifted in the function being lowered.
    pub(super) fn lifted(&self, res: Res) -> Option<Lifted> {
        match res {
            Res::Local(l) => self.local_fns.get(l).cloned(),
            _ => None,
        }
    }

    /// A call of a lifted local fn by its name: a direct call with the captures first.
    pub(super) fn lifted_target(&mut self, lifted: &Lifted) -> Target {
        Target::Lifted {
            f: lifted.f,
            ty_args: lifted.ty_args.clone(),
            call: lifted.call,
            captures: self.capture_args(lifted),
            ev: lifted.takes_ev.then(|| self.ev_arg()),
        }
    }

    /// A lifted local fn used as a value (`[fn.decl]`): a lambda that calls it. `id` is the
    /// reference, whose type is the function value's.
    pub(super) fn lifted_value(&mut self, id: ExprId, lifted: &Lifted) -> Expr {
        let ty = self.expr_ty(id).clone();
        let Ty::Fn(fn_ty) = &ty else {
            unreachable!("a local fn has a function type");
        };
        let mut params: Vec<Local> = fn_ty
            .params
            .iter()
            .map(|t| {
                let ty = self.ty(t);
                self.module.local("x", ty)
            })
            .collect();
        // A function value takes the evidence table (`ty_takes_ev`), and passes it on when the
        // lifted function takes it.
        let ev = self.ev_local();
        let mut args = self.capture_args(lifted);
        args.extend(params.iter().map(|&p| Expr::Var(p)));
        if lifted.takes_ev {
            args.push(Expr::Var(ev));
        }
        params.push(ev);
        Expr::Lambda {
            params,
            ty: self.ty(&ty),
            body: Box::new(Expr::Call {
                callee: Callee::Direct {
                    f: lifted.f,
                    ty_args: lifted.ty_args.clone(),
                },
                args,
                fails: lifted.call.fails,
                suspends: lifted.call.suspends,
            }),
            suspends: lifted.call.suspends,
        }
    }

    /// The values of the captures of `lifted`, at a call in its scope.
    fn capture_args(&self, lifted: &Lifted) -> Vec<Expr> {
        let captures = lifted.captures.iter();
        let mut args: Vec<Expr> = captures.map(|&l| Expr::Var(self.locals[l])).collect();
        if lifted.takes_self {
            let (_, value) = self.self_cap.as_ref().expect("a call inside the handler");
            args.push(value.clone());
        }
        args
    }

    /// Whether `expr` passes `self` as the capability of the handler around it, itself or in a
    /// lifted local fn it refers to.
    fn passes_self(&self, expr: ExprId) -> bool {
        let hir = self.hir;
        self.types.self_caps.contains(&expr)
            || matches!(hir.exprs[expr].kind, ExprKind::Path(Res::Local(l))
                if self.local_fns.get(l).is_some_and(|lifted| lifted.takes_self))
            || hir
                .child_exprs(expr)
                .into_iter()
                .any(|e| self.passes_self(e))
    }

    /// The body of a function or lambda that takes the evidence table `p`: the table its caller
    /// passes is the body's table (`[effect.with]`). [`Lowerer::bound`] is empty here.
    pub(super) fn body_with_ev(&mut self, p: Local, body: ExprId) -> Expr {
        let outer = self.ev;
        self.ev = Some(p);
        let body = self.expr(body);
        self.ev = outer;
        body
    }

    /// Adds to `out` the HIR locals of the enclosing scopes that `expr` refers to: those already
    /// lowered (bound before the declaration), and the captures of the lifted local fns it refers
    /// to. Locals bound inside `expr` are lowered later, so they are not in [`Lowerer::locals`]
    /// yet.
    pub(super) fn captures(
        &self,
        expr: ExprId,
        out: &mut Vec<LocalId>,
        seen: &mut FxHashSet<LocalId>,
    ) {
        let hir = self.hir;
        if let ExprKind::Path(Res::Local(l)) = hir.exprs[expr].kind {
            let refs = match self.local_fns.get(l) {
                Some(lifted) => lifted.captures.clone(),
                None if self.locals.get(l).is_some() => vec![l],
                None => Vec::new(),
            };
            for l in refs {
                if seen.insert(l) {
                    out.push(l);
                }
            }
        }
        for child in hir.child_exprs(expr) {
            self.captures(child, out, seen);
        }
        if let ExprKind::Provide { handler } = hir.exprs[expr].kind
            && let Some(Item::Handler(h)) = hir.item(handler)
        {
            for &inner in &h.inner {
                self.handler_captures(inner, out, seen);
            }
        }
    }

    /// As [`Self::captures`], for all bodies of the handler `def`.
    pub(super) fn handler_captures(
        &self,
        def: DefId,
        out: &mut Vec<LocalId>,
        seen: &mut FxHashSet<LocalId>,
    ) {
        let Some(Item::Handler(h)) = self.hir.item(def) else {
            return;
        };
        let bodies = h.ops.iter().filter_map(|op| op.body).chain(h.init);
        for body in bodies.chain(h.release.map(|(_, body)| body)) {
            self.captures(body, out, seen);
        }
        for &inner in &h.inner {
            self.handler_captures(inner, out, seen);
        }
    }

    /// The number of type parameters of the definition being lowered and the indices of the set
    /// ones, which a local fn in it shares. Fns and handlers have type parameters. Those of a
    /// handler (for an inner handler, its outer handler's) are the type parameters of all its IR
    /// functions, so they are shared by the local fns in its init, release and operations, and
    /// are never sets (`[effect.handler]`).
    pub(super) fn enclosing_type_params(&mut self) -> (usize, Vec<usize>) {
        let Some(def) = self.current_def else {
            return (0, Vec::new());
        };
        let hir = self.hir;
        if matches!(hir.item(def), Some(Item::Handler(_))) {
            return (self.handler_type_params(def), Vec::new());
        }
        let is_fn = matches!(hir.item(def), Some(Item::Fn(_) | Item::TraitFn(_)))
            || matches!(hir.defs[def].kind, DefKind::TraitFn | DefKind::ImplFn);
        if !is_fn {
            return (0, Vec::new());
        }
        let (_, n, sets) = self.signature(def);
        (n, sets)
    }

    /// The type arguments with which the enclosing function calls a function lifted from it.
    pub(super) fn enclosing_ty_args(
        &mut self,
        type_params: usize,
        set_params: &[usize],
    ) -> Vec<TypeId> {
        (0..type_params)
            .map(|i| {
                let param = self.module.type_param(i);
                if set_params.contains(&i) {
                    self.module.intern(Type::Set(SetSummary {
                        params: vec![param],
                        ..SetSummary::default()
                    }))
                } else {
                    param
                }
            })
            .collect()
    }

    /// A name for a lifted local fn, unique in the module: the enclosing function's name, `$` and
    /// its own name (`$` never appears in Emela names).
    pub(super) fn lifted_name(&self, name: &str) -> String {
        let base = format!("{}${name}", self.fn_name);
        let taken = |n: &str| self.module.functions.iter().any(|(_, f)| f.name == n);
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|i| format!("{base}${i}"))
            .find(|n| !taken(n))
            .expect("some suffix is free")
    }
}
