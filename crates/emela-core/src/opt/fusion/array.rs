//! The array pipeline laws: map after map, and a fold after a map (D4/PR-031).
//!
//! `Std.Array.map` and `Std.Array.fold` are bundled std functions written in Emela. Their call
//! shape is the one the `List` pipeline laws match — four type arguments (the element type, the
//! result or accumulator type and the two set parameters), the array first and the evidence table
//! last — so the two laws are the `List` ones with [`CoreFn::ArrayMap`] and [`CoreFn::ArrayFold`]
//! in place of [`CoreFn::ListMap`] and [`CoreFn::ListFold`]. The bodies are in [`super::list`],
//! beside the shapes; the two functions here are the law entries, so the registry's table and the
//! contract's prose stay beside the counter each law fills.
//!
//! # Why an array law is not a list law
//!
//! The two traversals the laws remove build an *array* between them. `Array.map` builds a list of
//! the results and calls `Array.from_list` on it, so the intermediate value is one allocation of a
//! flat block of elements plus the list it was built from; `Array.fold` then walks the second
//! array. Composing the functions removes both traversals of the intermediate array. A list
//! pipeline law cannot see the calls, because they are calls of different bundled functions.
//!
//! # Representation
//!
//! Lowering records `Std.Array.map` and `Std.Array.fold` as [`CoreFn::ArrayMap`] and
//! [`CoreFn::ArrayFold`] ([`crate::lower`]'s `core_fn`). Both functions are marked as failing in
//! the IR — their function parameter is effect-polymorphic, so a call to the parameter may fail —
//! and δ never copies a function that fails, so recording the identities changes no other pass's
//! decision: the call stays a call, and the laws can match it by identity, never by name.
//!
//! `Std.Map` has no `map` and no law here. It has `map_values`, whose call shape is a different
//! one (three value type parameters, a three-parameter fold step), and it rebuilds a tree rather
//! than a flat block; a fold after it is a separate law with its own contract, not this shape.
//!
//! # Registry entries
//!
//! These are the bodies of the registry entries [`LawId::ArrayMapMap`] and
//! [`LawId::ArrayFoldMap`], in that registry order; the registry's flags, order and budget are in
//! [`super`], and the contract text of each law is beside its entry in [`super::law`].

use crate::intrinsics::Builtin;
use crate::ir::{Callee, Expr, FnType, Lit, Local, Module, Type, TypeId};
use crate::opt::analysis::effect::EffectSummaries;
use crate::opt::{CoreFn, CoreFns, PassStats, each_body};

use super::LawRun;
use super::list::{
    self, CoreCall, compose_all, compose_fold_over, compose_map_over, core_call, increment,
    inlined_step, less_than, param_type, range_args, takes_ev,
};
use super::option::has_repr;

/// Rewrites `Array.map(Array.map(a, f), g)` to `Array.map(a, λx. g(f x))`.
///
/// Preconditions: the callee is the bundled `Std.Array.map` ([`CoreFn::ArrayMap`]) with its four
/// type arguments and three arguments (`a`, `f`, `ev`), and its `a` argument is a direct call of
/// the same function in the same shape; neither call fails or suspends. `f` and `g` are a lambda
/// literal or a reference to a top-level function, their instantiated types are pure (no failure,
/// no suspension, no evidence table), and their bodies may neither use an effect nor fail nor
/// suspend. At most one of `f` and `g` may reach a defect or diverge. The site is within the
/// code-size budget.
/// Postconditions: the result is the array of `g(f(x))` for each element `x` of `a`, in the order
/// of `a`. `f` and `g` are called once per element, `f` before `g`; the intermediate array is not
/// made. The fused call keeps the outer call's type arguments and evidence argument, so it is the
/// same `Array.map` call the source's outer call was.
/// Preserves: evaluation order, effects, failures, suspension points and drop points. `f` and `g`
/// are quiet, so the per-element interleaving `g(f x)` has the same observable behaviour as the
/// two traversals; at most one of them may stop the program (a defect or a divergence), so the
/// first stop is the same call of the same function. `a` is still evaluated first and the evidence
/// argument last; a lambda literal is made once before the call instead of before its own
/// traversal, which is not observable because making a lambda has no effect. The inner call's
/// evidence argument (a local or `()`) is dropped with the inner call.
/// Deopt: any other shape (a user's `map`, an indirect call, other type arguments or arguments);
/// a function value that is neither a lambda literal nor a reference to a top-level function; a
/// `dbg` or any other effect, failure or suspension in `f` or `g`; two steps that may each stop
/// the program; a site over the code-size budget. A deopt at a nested site is counted in
/// `Stats::deopt`.
/// Measures: `Stats::array_map_map`; the array pipelines of a program that maps an array twice (the
/// intermediate array, which is one flat allocation plus the list `Array.map` builds it from).
pub(super) fn map_map(m: &mut Module, core_fns: &CoreFns, summaries: &EffectSummaries) -> LawRun {
    let run = compose_all(m, core_fns, summaries, |m, e, core_fns, summaries| {
        compose_map_over(m, e, core_fns, summaries, CoreFn::ArrayMap)
    });
    LawRun {
        applied: run.applied,
        stats: PassStats {
            array_map_map: run.applied,
            deopt: run.deopt,
            ..PassStats::default()
        },
    }
}

/// Rewrites `Array.fold(Array.map(a, f), init, g)` to
/// `Array.fold(a, init, λacc, x. g(acc, f x))`.
///
/// Preconditions: the callee is the bundled `Std.Array.fold` ([`CoreFn::ArrayFold`]) with its four
/// type arguments and four arguments (`a`, `from`, `f`, `ev`), and its `a` argument is a direct
/// call of `Std.Array.map` ([`CoreFn::ArrayMap`]) in the shape above; neither call fails or
/// suspends. `f` and `g` are a lambda literal or a reference to a top-level function, their
/// instantiated types are pure, and their bodies may neither use an effect nor fail nor suspend.
/// Among `f`, `g` and `init`, at most one may stop the program. The site is within the code-size
/// budget.
/// Postconditions: the result is the last accumulator of folding `g(acc, f(x))` over `a`, or `init`
/// when `a` is empty. `f` and `g` are called once per element, `f` before `g`, in the order of
/// `a`; the intermediate array is not made. The fold keeps its accumulator type, its type
/// arguments and its evidence argument.
/// Preserves: evaluation order, effects, failures, suspension points and drop points. `f` and `g`
/// are quiet, so the interleaving of their calls is not observable. `init` moves from after the
/// whole map to the fold's first argument; that is not observable because at most one of `init`,
/// `f` and `g` may produce an event or stop the program, so no event of another one can be
/// overtaken. `a` is still evaluated first and the evidence argument last. The inner call's
/// evidence argument (a local or `()`) is dropped with the inner call.
/// Deopt: the same refusals as [`map_map`], with `Std.Array.fold` as the outer call.
/// Measures: `Stats::array_fold_map`; the fold pipelines of a program that folds a mapped array
/// (the intermediate array, which is one flat allocation plus the list `Array.map` builds it
/// from).
pub(super) fn fold_map(m: &mut Module, core_fns: &CoreFns, summaries: &EffectSummaries) -> LawRun {
    let run = compose_all(m, core_fns, summaries, |m, e, core_fns, summaries| {
        compose_fold_over(
            m,
            e,
            core_fns,
            summaries,
            CoreFn::ArrayMap,
            CoreFn::ArrayFold,
        )
    });
    LawRun {
        applied: run.applied,
        stats: PassStats {
            array_fold_map: run.applied,
            deopt: run.deopt,
            ..PassStats::default()
        },
    }
}

/// Rewrites `Array.fold(a, init, f)` to a loop over the positions of `a` (the contract is
/// [`LawId::ArrayFold`]'s in [`super::law`]).
pub(super) fn fold(m: &mut Module, core_fns: &CoreFns) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |m, e| {
        rewrite(m, e, &mut changed, &mut |m, e| fold_loop(m, e, core_fns))
    });
    LawRun {
        applied: changed,
        stats: PassStats {
            array_fold: changed,
            ..PassStats::default()
        },
    }
}

/// Rewrites `Array.from_list(List.filter(Array.to_list(a), p))` for a pure `p` to a loop over the
/// positions of `a` (the contract is [`LawId::ArrayFilter`]'s in [`super::law`]).
pub(super) fn filter(m: &mut Module, core_fns: &CoreFns) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |m, e| {
        rewrite(m, e, &mut changed, &mut |m, e| {
            filter_positions(m, e, core_fns)
        })
    });
    LawRun {
        applied: changed,
        stats: PassStats {
            array_filter: changed,
            ..PassStats::default()
        },
    }
}

/// Rewrites `Array.map(a, f)` for a pure `f` to `ArrayMapRange` over the positions of `a` (the
/// contract is [`LawId::ArrayMap`]'s in [`super::law`]).
pub(super) fn map(m: &mut Module, core_fns: &CoreFns) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |m, e| {
        rewrite(m, e, &mut changed, &mut |m, e| {
            map_positions(m, e, core_fns)
        })
    });
    LawRun {
        applied: changed,
        stats: PassStats {
            array_map: changed,
            ..PassStats::default()
        },
    }
}

type RewriteFn<'a> = &'a mut dyn FnMut(&mut Module, &Expr) -> Option<Expr>;

fn rewrite(m: &mut Module, e: &mut Expr, changed: &mut u32, one: RewriteFn<'_>) {
    crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, changed, one));
    if let Some(new) = one(m, e) {
        *e = new;
        *changed += 1;
    }
}

/// `Array.load_unchecked(a, i)`.
fn load(elem: TypeId, a: Local, i: Local) -> Expr {
    Expr::Builtin {
        op: Builtin::ArrayLoadUnchecked,
        ty_args: vec![elem],
        args: vec![Expr::Var(a), Expr::Var(i)],
    }
}

/// `Array.size(a)`.
fn size(elem: TypeId, a: Local) -> Expr {
    Expr::Builtin {
        op: Builtin::ArraySize,
        ty_args: vec![elem],
        args: vec![Expr::Var(a)],
    }
}

/// The `lo` and `hi` of `Array.from_list(List.range(lo, hi))`, if `e` is one. Element `i` of that
/// array is `lo + i`, so a loop over it needs neither the array nor the list.
fn range_array<'a>(e: &'a Expr, core_fns: &CoreFns) -> Option<(&'a Expr, &'a Expr)> {
    let Expr::Builtin {
        op: Builtin::ArrayFromList,
        args,
        ..
    } = e
    else {
        return None;
    };
    range_args(args.first()?, core_fns)
}

fn let_(var: Local, value: Expr, body: Expr) -> Expr {
    Expr::Let {
        var,
        value: Box::new(value),
        body: Box::new(body),
    }
}

fn fold_loop(m: &mut Module, e: &Expr, core_fns: &CoreFns) -> Option<Expr> {
    let c = core_call(e, core_fns, CoreFn::ArrayFold, 4, 4)?;
    let (elem, b) = (c.ty_args[0], c.ty_args[1]);
    if !has_repr(m, elem) {
        return None;
    }
    let f_ty = param_type(m, *c.f, 2, c.ty_args);
    let ev = takes_ev(m, f_ty)?.then_some(&c.args[3]);
    if let Some((lo, hi)) = range_array(&c.args[0], core_fns) {
        return Some(list::fold_loop(
            m,
            lo.clone(),
            hi.clone(),
            c.args[1].clone(),
            c.args[2].clone(),
            c.args[3].clone(),
            c.fails,
            c.suspends,
            b,
            f_ty,
            ev.is_some(),
        ));
    }
    let array_ty = m.intern(Type::Array(elem));
    let a = m.local("a", array_ty);
    let n = m.local("n", TypeId::INT);
    let init = m.local("init", b);
    let i = m.local("i", TypeId::INT);
    let acc = m.local("acc", b);
    let x = m.local("x", elem);
    let (step, closure) = match inlined_step(&c.args[2], &[acc, x], ev) {
        Some(body) => (body, None),
        None => {
            let f = m.local("f", f_ty);
            let mut args = vec![Expr::Var(acc), Expr::Var(x)];
            args.extend(ev.cloned());
            let call = Expr::Call {
                callee: Callee::Indirect(Box::new(Expr::Var(f))),
                args,
                fails: c.fails,
                suspends: c.suspends,
            };
            (call, Some(f))
        }
    };
    let next = m.local("next", b);
    let body = Expr::If {
        cond: Box::new(less_than(i, n)),
        then: Box::new(let_(
            x,
            load(elem, a, i),
            let_(next, step, Expr::Recur(vec![increment(i), Expr::Var(next)])),
        )),
        else_: Box::new(Expr::Var(acc)),
    };
    let loop_ = Expr::Loop {
        vars: vec![i, acc],
        inits: vec![Expr::Lit(Lit::Int(0)), Expr::Var(init)],
        body: Box::new(body),
    };
    let inner = match closure {
        Some(f) => let_(f, c.args[2].clone(), loop_),
        None => loop_,
    };
    Some(let_(
        a,
        c.args[0].clone(),
        let_(n, size(elem, a), let_(init, c.args[1].clone(), inner)),
    ))
}

/// The call `f(x)` of the function that `c` (`Array.map` or `List.filter`) gets as its second
/// argument, with the evidence table of `c`, its third. `None` unless `f` is a lambda literal or a
/// reference to a top-level function, and its instantiated type is pure.
///
/// A copy of `Array.map` that needs no table does not take one (`crate::mono`). It calls `f`, which
/// takes a table like every function value, with the empty one, and so does this.
fn pure_step(m: &mut Module, c: &CoreCall<'_>, x: Local) -> Option<Expr> {
    let f_ty = param_type(m, *c.f, 1, c.ty_args);
    let Type::Fn(ft) = m.ty(f_ty) else {
        return None;
    };
    if ft.fails || ft.suspends || ft.uses {
        return None;
    }
    let empty = Expr::Provide {
        base: None,
        bindings: Vec::new(),
    };
    let ev = ft.ev.then_some(c.args.get(2).unwrap_or(&empty));
    match &c.args[1] {
        f @ Expr::Lambda { .. } => inlined_step(f, &[x], ev),
        Expr::Fn { f, ty_args } => {
            let mut args = vec![Expr::Var(x)];
            if m.takes_ev(*f) {
                args.push(ev?.clone());
            }
            Some(Expr::Call {
                callee: Callee::Direct {
                    f: *f,
                    ty_args: ty_args.clone(),
                },
                args,
                fails: false,
                suspends: false,
            })
        }
        _ => None,
    }
}

fn filter_positions(m: &mut Module, e: &Expr, core_fns: &CoreFns) -> Option<Expr> {
    let Expr::Builtin {
        op: Builtin::ArrayFromList,
        ty_args,
        args,
    } = e
    else {
        return None;
    };
    let ([elem], [filtered]) = (&ty_args[..], &args[..]) else {
        return None;
    };
    let elem = *elem;
    let c = core_call(filtered, core_fns, CoreFn::ListFilter, 3, 3)?;
    let Expr::Builtin {
        op: Builtin::ArrayToList,
        ty_args: from,
        args: source,
    } = &c.args[0]
    else {
        return None;
    };
    if from[..] != [elem] || c.ty_args[0] != elem || c.fails || c.suspends || !has_repr(m, elem) {
        return None;
    }
    let array_ty = m.intern(Type::Array(elem));
    let a = m.local("a", array_ty);
    let n = m.local("n", TypeId::INT);
    let i = m.local("i", TypeId::INT);
    let k = m.local("k", TypeId::INT);
    let out = m.local("out", array_ty);
    let x = m.local("x", elem);
    let kept = m.local("kept", TypeId::INT);
    let step = pure_step(m, &c, x)?;
    let written = Expr::Builtin {
        op: Builtin::ArraySet,
        ty_args: vec![elem],
        args: vec![Expr::Var(out), Expr::Var(k), Expr::Var(x)],
    };
    let count = Expr::If {
        cond: Box::new(step),
        then: Box::new(increment(k)),
        else_: Box::new(Expr::Var(k)),
    };
    let body = Expr::If {
        cond: Box::new(less_than(i, n)),
        then: Box::new(let_(
            x,
            load(elem, a, i),
            let_(
                kept,
                count,
                Expr::Recur(vec![increment(i), Expr::Var(kept), written]),
            ),
        )),
        else_: Box::new(Expr::Builtin {
            op: Builtin::ArraySlice,
            ty_args: vec![elem],
            args: vec![Expr::Var(out), Expr::Lit(Lit::Int(0)), Expr::Var(k)],
        }),
    };
    let loop_ = Expr::Loop {
        vars: vec![i, k, out],
        inits: vec![Expr::Lit(Lit::Int(0)), Expr::Lit(Lit::Int(0)), Expr::Var(a)],
        body: Box::new(body),
    };
    Some(let_(
        a,
        source.first()?.clone(),
        let_(n, size(elem, a), loop_),
    ))
}

/// The call of `Array.map` in `e`, with the types of the elements it reads and makes. In a
/// monomorphic module the call has no type arguments, and no evidence table when the function is
/// pure; the signature of the copy it calls says the types.
fn map_call<'a>(
    m: &Module,
    e: &'a Expr,
    core_fns: &CoreFns,
) -> Option<(CoreCall<'a>, TypeId, TypeId)> {
    if let Some(c) = core_call(e, core_fns, CoreFn::ArrayMap, 4, 3) {
        let (elem, b) = (c.ty_args[0], c.ty_args[1]);
        return Some((c, elem, b));
    }
    let c = core_call(e, core_fns, CoreFn::ArrayMap, 0, 2)?;
    let f = &m.functions[*c.f];
    let (Type::Array(elem), Type::Array(b)) = (m.ty(m.locals[f.params[0]].ty), m.ty(f.ret)) else {
        return None;
    };
    Some((c, *elem, *b))
}

fn map_positions(m: &mut Module, e: &Expr, core_fns: &CoreFns) -> Option<Expr> {
    let (c, elem, b) = map_call(m, e, core_fns)?;
    if !has_repr(m, elem) || !has_repr(m, b) || c.fails || c.suspends {
        return None;
    }
    let i = m.local("i", TypeId::INT);
    let ty = m.func(FnType::pure(vec![TypeId::INT], b));
    if let Some((lo, hi)) = range_array(&c.args[0], core_fns) {
        let lambda = Expr::Lambda {
            params: vec![i],
            ty,
            body: Box::new(pure_step(m, &c, i)?),
            suspends: false,
        };
        return Some(Expr::Builtin {
            op: Builtin::ArrayMapRange,
            ty_args: vec![b, ty],
            args: vec![lo.clone(), hi.clone(), lambda],
        });
    }
    let array_ty = m.intern(Type::Array(elem));
    let a = m.local("a", array_ty);
    let x = m.local("x", elem);
    let step = pure_step(m, &c, x)?;
    let lambda = Expr::Lambda {
        params: vec![i],
        ty,
        body: Box::new(let_(x, load(elem, a, i), step)),
        suspends: false,
    };
    Some(let_(
        a,
        c.args[0].clone(),
        Expr::Builtin {
            op: Builtin::ArrayMapRange,
            ty_args: vec![b, ty],
            args: vec![Expr::Lit(Lit::Int(0)), size(elem, a), lambda],
        },
    ))
}
