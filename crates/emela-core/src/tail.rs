//! Self tail call loopification (spec 6.8).
//!
//! A function with a direct call to itself in tail position of its body is rewritten to
//!
//! ```text
//! fn f(p0, p1) = Loop { vars: [q0, q1], inits: [p0, p1], body: body[p := q] }
//! ```
//!
//! and each tail-position `f(a, b)` becomes `Recur([a, b])`. The loop variables `q` are bound
//! afresh on each iteration, so a lambda capturing them is not overwritten by later iterations.
//!
//! Fallible self tail calls (`fails: true`) are loopified too. A failure of a tail-position call
//! propagates straight to the caller, so failing on the next iteration gives the same result.
//!
//! A generic function can call itself with type arguments other than its own type parameters
//! (`[type.inference]`), as can a default implementation of a trait function, for another type
//! (`[trait.decl]`). Such a call is not a next iteration: the loop variables would get values of
//! other types, and the body, which monomorphization copies for one instantiation, would treat them
//! by the types of the first. A function with one is left as it is. Monomorphization makes a
//! function of each instantiation and loopifies those ([`loopify_copies`]). For instantiations that
//! differ only in sets (the E and R of function values) it makes one function. If several different
//! copies keep calling each other in tail position, they share a loop ([`copies`]).
//!
//! A call through a trait or one exposed by optimisation can turn out to be a self tail call
//! too, and is loopified after monomorphization ([`copies`]).

mod copies;

pub(crate) use copies::loopify_copies;
use rustc_hash::FxHashMap;

use crate::ir::*;

pub fn loopify(module: &mut Module) {
    let ids: Vec<FnId> = module.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        loopify_function(module, id);
    }
}

/// Does nothing if there is no self tail call, or if one is for another instantiation of the
/// function. Returns whether the function was rewritten.
pub fn loopify_function(module: &mut Module, f: FnId) -> bool {
    // A const's zero-argument entry point must pass through the runtime cell on every reference.
    // Loopifying a self-tail-call in its initializer bypasses that guard and can hang forever.
    if module.functions[f].constant {
        return false;
    }
    let calls = self_tail_calls(module, f);
    if calls.is_empty() || !calls.iter().all(|args| is_same_instantiation(module, args)) {
        return false;
    }
    let params = module.functions[f].params.clone();
    let arity = params.len();
    let vars: Vec<Local> = params
        .iter()
        .map(|&p| {
            let data = module.locals[p].clone();
            module.local(&data.hint, data.ty)
        })
        .collect();
    let subst: FxHashMap<Local, Local> = params.iter().copied().zip(vars.iter().copied()).collect();

    let func = &mut module.functions[f];
    let mut body = std::mem::replace(&mut func.body, Expr::Lit(Lit::Unit));
    rename(&mut body, &subst);
    rewrite_tail(&mut body, &|callee, args| {
        (callee == f && args.len() == arity).then(|| Expr::Recur(std::mem::take(args)))
    });
    func.body = Expr::Loop {
        vars,
        inits: params.into_iter().map(Expr::Var).collect(),
        body: Box::new(body),
    };
    true
}

/// Whether a call of a function in its own body passes the type parameters on as they are, so that
/// it is for the instantiation the body is in. A set type parameter is passed on as the set of
/// nothing but its elements.
fn is_same_instantiation(module: &Module, ty_args: &[TypeId]) -> bool {
    ty_args
        .iter()
        .enumerate()
        .all(|(i, &arg)| match module.ty(arg) {
            Type::Param(p) => *p == i,
            Type::Set(set) => {
                !(set.fails || set.suspends || set.ev)
                    && matches!(set.params[..], [p] if *module.ty(p) == Type::Param(i))
            }
            _ => false,
        })
}

/// The type arguments of each self tail call. If any goes to another suspending copy, leave
/// them all for the shared loop. A loop here would hide the other calls in its body.
pub(crate) fn self_tail_calls(module: &Module, f: FnId) -> Vec<&[TypeId]> {
    let func = &module.functions[f];
    let mut calls = Vec::new();
    let mut other_copy = false;
    tail_calls(&func.body, &mut |callee, ty_args, arity| {
        if callee == f && arity == func.params.len() {
            calls.push(ty_args);
        } else if callee != f && module.same_definition(f, callee) {
            other_copy = true;
        }
    });
    if other_copy { Vec::new() } else { calls }
}

/// Visits direct calls in tail position, including the right side of a short-circuit operator.
fn tail_calls<'a>(e: &'a Expr, visit: &mut impl FnMut(FnId, &'a [TypeId], usize)) {
    match e {
        Expr::Call {
            callee: Callee::Direct { f, ty_args },
            args,
            ..
        } => visit(*f, ty_args, args.len()),
        Expr::Let { body, .. } => tail_calls(body, visit),
        Expr::If { then, else_, .. } => {
            tail_calls(then, visit);
            tail_calls(else_, visit);
        }
        // An escape's target and guards are not in tail position (its arms can run after them); the
        // bodies of its arms are (`[fn.loop]`).
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            for arm in arms {
                tail_calls(&arm.body, visit);
            }
        }
        // The right side of a short-circuit operator is in tail position too.
        Expr::Binary {
            op: BinOp::And | BinOp::Or,
            rhs,
            ..
        } => tail_calls(rhs, visit),
        _ => {}
    }
}

/// Replaces the selected tail calls. A short-circuit operator must become an if when its
/// right-hand side continues the loop. Returns whether a call was replaced.
fn rewrite_tail(e: &mut Expr, replace: &impl Fn(FnId, &mut Vec<Expr>) -> Option<Expr>) -> bool {
    match e {
        Expr::Call {
            callee: Callee::Direct { f, .. },
            args,
            ..
        } => {
            let Some(new) = replace(*f, args) else {
                return false;
            };
            *e = new;
            true
        }
        Expr::Let { body, .. } => rewrite_tail(body, replace),
        Expr::If { then, else_, .. } => {
            // Visit both branches even when the first one changed.
            rewrite_tail(then, replace) | rewrite_tail(else_, replace)
        }
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            let mut changed = false;
            for arm in arms {
                changed |= rewrite_tail(&mut arm.body, replace);
            }
            changed
        }
        Expr::Binary {
            op: op @ (BinOp::And | BinOp::Or),
            rhs,
            ..
        } => {
            if !rewrite_tail(rhs, replace) {
                return false;
            }
            let op = *op;
            let Expr::Binary { lhs, rhs, .. } = std::mem::replace(e, Expr::Lit(Lit::Unit)) else {
                unreachable!()
            };
            let (then, else_) = if op == BinOp::And {
                (rhs, Box::new(Expr::Lit(Lit::Bool(false))))
            } else {
                (Box::new(Expr::Lit(Lit::Bool(true))), rhs)
            };
            *e = Expr::If {
                cond: lhs,
                then,
                else_,
            };
            true
        }
        _ => false,
    }
}

/// Locals are unique, so shadowing need not be considered.
fn rename(e: &mut Expr, subst: &FxHashMap<Local, Local>) {
    if let Expr::Var(l) = e {
        if let Some(&new) = subst.get(l) {
            *l = new;
        }
        return;
    }
    for_each_child_mut(e, &mut |c| rename(c, subst));
}

/// Applies `f` to every direct subexpression (not patterns).
pub fn for_each_child_mut(e: &mut Expr, f: &mut impl FnMut(&mut Expr)) {
    match e {
        Expr::Lit(_) | Expr::Var(_) | Expr::Fn { .. } => {}
        Expr::Let { value, body, .. } => {
            f(value);
            f(body);
        }
        Expr::Call { callee, args, .. } => {
            match callee {
                Callee::Direct { .. } => {}
                Callee::Indirect(c) | Callee::Op { handler: c, .. } => f(c),
            }
            args.iter_mut().for_each(f);
        }
        Expr::Builtin { args, .. }
        | Expr::Ctor { args, .. }
        | Expr::Tuple(args)
        | Expr::Recur(args) => args.iter_mut().for_each(f),
        Expr::Field { base, .. } => f(base),
        Expr::List { elems, tail, .. } => {
            elems.iter_mut().for_each(&mut *f);
            if let Some(t) = tail {
                f(t);
            }
        }
        Expr::If { cond, then, else_ } => {
            f(cond);
            f(then);
            f(else_);
        }
        Expr::Match { scrutinee, arms } => {
            f(scrutinee);
            for arm in arms {
                if let Some(g) = &mut arm.guard {
                    f(g);
                }
                f(&mut arm.body);
            }
        }
        Expr::Binary { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        Expr::Unary { operand, .. } => f(operand),
        Expr::Lambda { body, .. } => f(body),
        Expr::Concat(parts) => {
            for p in parts {
                if let StrPart::Value(v, _) = p {
                    f(v);
                }
            }
        }
        Expr::Loop { inits, body, .. } => {
            inits.iter_mut().for_each(&mut *f);
            f(body);
        }
        Expr::Assert(a) => a.for_each_operand_mut(f),
        Expr::Fail(e) => f(e),
        Expr::Escape { body, arms } => {
            f(body);
            for arm in arms {
                if let Some(g) = &mut arm.guard {
                    f(g);
                }
                f(&mut arm.body);
            }
        }
        Expr::Use { ctx, .. } => f(ctx),
        Expr::Provide { base, bindings } => {
            if let Some(b) = base {
                f(b);
            }
            for (_, h) in bindings {
                f(h);
            }
        }
        Expr::Handler { ops, .. } => ops.iter_mut().for_each(f),
        Expr::With { binds, body } => {
            for b in binds {
                f(&mut b.value);
                if let Some(r) = &mut b.release {
                    f(&mut r.body);
                }
            }
            f(body);
        }
        Expr::Fiber { args, .. } => args.iter_mut().for_each(f),
    }
}
