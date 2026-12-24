//! Reuse of a matched value: a constructor of exactly the fields that an enclosing `match` bound is
//! the value the `match` took apart.
//!
//! ```text
//! match best { Some(pair) -> … Some(pair) … }   becomes   match best { Some(pair) -> … best … }
//! match pair { (i, d) -> … (i, d) … }           becomes   match pair { (i, d) -> … pair … }
//! ```
//!
//! A step of a fold that keeps the best element writes this: it takes the accumulator apart to
//! compare it, and puts it together again when the element is no better. Without the rule every
//! element allocates a copy of the accumulator.
//!
//! The rule works from the inside out, so a value taken apart by two nested matches is recognised:
//! `Some((i, d))` becomes `Some(pair)` and then `best`.
//!
//! # Contract
//!
//! ```text
//! Rule ID: rebuild
//! Theory: a value is equal to its constructor applied to its fields
//! Equation: match v { K(x) → C[K(x)] } → match v { K(x) → C[v] }
//! Preconditions: the scrutinee is a variable; the arm's pattern is constructors and tuples of
//!                variables, with at least one variable; the expression is the pattern read as an
//!                expression, with the same variables, and its type (the constructor with its type
//!                arguments) is the type of the scrutinee; every field is plain data: a number, a
//!                `Bool`, or a tuple or enum of them. The variable was not made by a constructor
//!                in the same function (see "What it leaves alone").
//! Postconditions: the constructor is not made; the value is the matched one. A second run changes
//!                 nothing.
//! Preserves: evaluation order, effects, failures, suspension points and drop points: building a
//!            value of variables does nothing observable, and plain data owns no finalizer.
//!            Values have no identity, so the two cannot be told apart.
//! Deopt: anything else is left alone. It is not counted: nearly every constructor is one.
//! Budget: non-increasing.
//! Measures: [`crate::opt::Stats::rebuild`]; a fold with an `Option` or a tuple as accumulator.
//! ```
//!
//! # What it leaves alone
//!
//! - **A field that is a reference with contents of its own** (a string, a list, an array). Using
//!   the matched value keeps it alive, and it holds the field: a field that was held once would be
//!   held twice, and an `Array.set` of it would copy the array instead of writing in place.
//! - **A literal in the pattern.** A `Float` literal matches with `==`, so `0.0` matches `-0.0`,
//!   and the matched value is not the one the literal would build.
//! - **A field the pattern ignores.** Its value is not known.
//! - **The inside of a lambda, a handler or a `with`.** Using the value there would change what the
//!   function captures.
//! - **A variable bound to a constructor or to a branch.** The LIR keeps such a value in registers
//!   when nothing but the `match` reads it (scalar replacement of aggregates). One more use would
//!   allocate it on every path, where the source allocates only on the path that rebuilds it.

use rustc_hash::FxHashSet;

use crate::ir::{Arm, Expr, Local, Module, Pat, Type, TypeId};
use crate::opt::{RuleStats, each_body};

/// How deep a field's type may nest tuples and enums before the rule gives up on it. It also ends
/// the walk of a recursive enum.
const MAX_TYPE_DEPTH: usize = 4;

/// Replaces each constructor that rebuilds a matched value by the variable that was matched.
pub(in crate::opt) fn rebuild(m: &mut Module) -> RuleStats {
    let mut applied = 0;
    each_body(m, &mut |m, body| {
        let mut made = FxHashSet::default();
        collect_made(body, &mut made);
        rewrite(m, body, &made, &mut Vec::new(), &mut applied);
    });
    RuleStats::applied(applied)
}

/// A variable that a `match` in scope took apart, with the pattern of the arm.
struct Known {
    var: Local,
    pat: Pat,
}

/// Collects the variables whose value the function itself builds, on every path or on some.
fn collect_made(e: &Expr, made: &mut FxHashSet<Local>) {
    if let Expr::Let { var, value, .. } = e
        && !matches!(
            **value,
            Expr::Call { .. } | Expr::Builtin { .. } | Expr::Field { .. } | Expr::Var(_)
        )
    {
        made.insert(*var);
    }
    e.for_each_child(&mut |c| collect_made(c, made));
}

fn rewrite(
    m: &mut Module,
    e: &mut Expr,
    made: &FxHashSet<Local>,
    known: &mut Vec<Known>,
    applied: &mut u32,
) {
    match e {
        Expr::Match { scrutinee, arms } => {
            rewrite(m, scrutinee, made, known, applied);
            let var = match **scrutinee {
                Expr::Var(var) if !made.contains(&var) => Some(var),
                _ => None,
            };
            for Arm { pat, guard, body } in arms {
                let depth = known.len();
                if let Some(var) = var
                    && is_rebuildable(m, pat)
                {
                    known.push(Known {
                        var,
                        pat: pat.clone(),
                    });
                }
                if let Some(guard) = guard {
                    rewrite(m, guard, made, known, applied);
                }
                rewrite(m, body, made, known, applied);
                known.truncate(depth);
            }
        }
        Expr::Lambda { .. } | Expr::Handler { .. } | Expr::With { .. } => {
            crate::tail::for_each_child_mut(e, &mut |c| {
                rewrite(m, c, made, &mut Vec::new(), applied);
            });
        }
        Expr::Ctor { .. } | Expr::Tuple(_) => {
            crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, made, known, applied));
            let found = known.iter().rev().find(|k| reads_as(&k.pat, e));
            if let Some(var) = found.map(|k| k.var)
                && has_type(m, e, m.locals[var].ty)
            {
                *e = Expr::Var(var);
                *applied += 1;
            }
        }
        _ => crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, made, known, applied)),
    }
}

/// Whether `pat` is constructors and tuples of variables of plain data, with at least one variable.
fn is_rebuildable(m: &mut Module, pat: &Pat) -> bool {
    fn variables(m: &mut Module, pat: &Pat, found: &mut bool) -> bool {
        match pat {
            Pat::Bind(x) => {
                *found = true;
                let ty = m.locals[*x].ty;
                is_plain(m, ty, 0)
            }
            Pat::Ctor { fields, .. } | Pat::Tuple(fields) => {
                fields.iter().all(|f| variables(m, f, found))
            }
            Pat::Wild | Pat::Lit(_) | Pat::List { .. } => false,
        }
    }
    let mut found = false;
    !matches!(pat, Pat::Bind(_)) && variables(m, pat, &mut found) && found
}

/// Whether a value of `ty` is a number, a `Bool`, or a tuple or enum of them.
fn is_plain(m: &mut Module, ty: TypeId, depth: usize) -> bool {
    if depth > MAX_TYPE_DEPTH {
        return false;
    }
    match m.ty(ty).clone() {
        Type::Int
        | Type::Int64
        | Type::UInt8
        | Type::UInt
        | Type::UInt64
        | Type::Float
        | Type::Bool => true,
        Type::Tuple(tys) => tys.into_iter().all(|ty| is_plain(m, ty, depth + 1)),
        // A value of an external type is a handle of the host.
        Type::Enum(id, _) if m.enums[id].external => false,
        Type::Enum(id, args) => {
            let fields: Vec<TypeId> = m.enums[id]
                .variants
                .iter()
                .flat_map(|v| v.tys.iter().copied())
                .collect();
            fields.into_iter().all(|ty| {
                let ty = m.types.subst(ty, &args);
                is_plain(m, ty, depth + 1)
            })
        }
        _ => false,
    }
}

/// Whether `e` is `pat` read as an expression.
fn reads_as(pat: &Pat, e: &Expr) -> bool {
    let all = |pats: &[Pat], es: &[Expr]| {
        pats.len() == es.len() && pats.iter().zip(es).all(|(p, e)| reads_as(p, e))
    };
    match (pat, e) {
        (Pat::Bind(x), Expr::Var(y)) => x == y,
        (Pat::Tuple(pats), Expr::Tuple(es)) => all(pats, es),
        (Pat::Ctor { ctor, fields }, Expr::Ctor { ctor: c, args, .. }) => {
            ctor == c && all(fields, args)
        }
        _ => false,
    }
}

/// Whether `e`, which reads as a pattern, has the type `ty`. The constructors `None` and `Err(e)`
/// belong to many types, and the same fields do not make them the same.
fn has_type(m: &mut Module, e: &Expr, ty: TypeId) -> bool {
    match (e, m.ty(ty).clone()) {
        (Expr::Var(x), _) => m.locals[*x].ty == ty,
        (Expr::Tuple(es), Type::Tuple(tys)) => {
            es.len() == tys.len() && es.iter().zip(tys).all(|(e, ty)| has_type(m, e, ty))
        }
        (
            Expr::Ctor {
                ctor,
                ty_args,
                args,
            },
            Type::Enum(id, tys),
        ) => {
            let fields = m.variant(*ctor).tys.clone();
            ctor.enum_id == id
                && *ty_args == tys
                && args.iter().zip(fields).all(|(e, field)| {
                    let field = m.types.subst(field, &tys);
                    has_type(m, e, field)
                })
        }
        _ => false,
    }
}
