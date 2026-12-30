//! Option fusion laws: `Option.or` and a match, on `Array.get` and on `Bytes.get`.
//!
//! `Option.or(Array.get(a, i), d)` becomes the internal `ArrayGetOr(a, i, d)`, and
//! `match Array.get(a, i) { Some(x) -> …; None -> … }` becomes a bounds test with
//! `ArrayLoadUnchecked`. The same two shapes on `Bytes.get(b, i)` become the internal
//! `BytesGetOr`: a byte is 0 to 255, so `BytesGetOr(b, i, -1)` tells the arms of the `match` apart.
//! All of them remove the `Some` allocation, which is most of some programs' allocations, and keep
//! the evaluation order and every failure, effect and drop point.
//!
//! All of them produce the element, so the element type must have a representation. The passes run
//! before monomorphisation, which is what makes the check read a type parameter as open: it may
//! be instantiated with `()`, and a value without representation has no destination in the Flow
//! IR. A type parameter therefore deopts (see [`has_repr`]). A byte is an `Int`, which has one.
//!
//! These are the bodies of the registry entries [`LawId::OptionOr`], [`LawId::ArrayGetMatch`],
//! [`LawId::BytesOptionOr`] and [`LawId::BytesGetMatch`]; the registry's flags, order and budget
//! are in [`super`], and the contract text of each law is beside its entry in [`super::law`].

use rustc_hash::FxHashMap;

use crate::intrinsics::Builtin;
use crate::ir::{
    Arm, BinOp, Callee, EnumId, Expr, FnId, Lit, Local, Module, OPTION_NONE, OPTION_SOME, OpTy,
    Pat, Type, TypeId,
};
use crate::opt::{CoreFn, CoreFns, PassStats, each_body};

use super::LawRun;

/// Rewrites `Option.or(Array.get(a, i), d)` to `ArrayGetOr(a, i, d)`.
///
/// Preconditions: the callee is the bundled core `Option.or` ([`CoreFn::OptionOr`]), the call
/// neither fails nor suspends, its element type is the element type of the `Array.get` (the
/// call's one type argument before monomorphisation; after it, calls carry none and the
/// element type is the callee copy's result type), and that type is known to have a
/// representation ([`has_repr`]).
/// Postconditions: the value is the element at `i`, or `d`; each of `a`, `i`, `d` is evaluated
/// once, in that order. `d` is evaluated even when `i` is in range, as before.
/// Preserves: evaluation order, failures and effects of the arguments, and drop points. The
/// `Some` the original call made is not observable.
/// Deopt: a call that is not this shape (an indirect call, a user's `or`, another element type,
/// an element type that may have no representation, a failing or suspending callee) is left
/// alone.
/// Measures: `matmul`, `fannkuch` and `spectral` (the `Option.or` part of their `Some`
/// allocations).
pub(super) fn option_or(m: &mut Module, core_fns: &CoreFns) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |m, e| {
        rewrite_option_or(m, e, core_fns, Builtin::ArrayGet, &mut changed)
    });
    LawRun {
        applied: changed,
        stats: PassStats {
            option_or: changed,
            ..PassStats::default()
        },
    }
}

/// Rewrites `match Array.get(a, i) { Some(x) -> …; None -> … }` to a bounds test and a load.
///
/// Preconditions: the scrutinee is a direct `Array.get(a, i)` (a `let`-bound read reaches this
/// form by forwarding, which runs before the laws; see [`super::forward`]); the arms are exactly
/// one `Some(x)` or `Some(_)` and one `None`, in either order, with no guards; the element type
/// is known to have a representation ([`has_repr`]).
/// Postconditions: `a` and `i` are evaluated once each, in that order, before the test; the
/// `Some` arm's body sees the element, and the `None` arm's body runs when `i < 0` or
/// `i >= Array.size(a)`. The `Some` wrapper is not made.
/// Preserves: evaluation order, failures and effects of the scrutinee and both bodies, and drop
/// points.
/// Deopt: a `match` on a `let`-bound scrutinee that forwarding cannot move to the scrutinee
/// (read twice, read after a non-inert evaluation, or read only where it may not run); neither
/// is any other pattern shape, a guarded arm, or an element type that may have no
/// representation.
/// Measures: `matmul` (its `match Array.get` is most of its `Some` allocations).
///
/// `core_fns` is unused: the scrutinee is recognised by its builtin.
pub(super) fn array_get_match(m: &mut Module, _core_fns: &FxHashMap<FnId, CoreFn>) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |m, e| {
        rewrite_get_match(m, e, Builtin::ArrayGet, &mut changed)
    });
    LawRun {
        applied: changed,
        stats: PassStats {
            array_get_match: changed,
            ..PassStats::default()
        },
    }
}

/// Rewrites `Option.or(Bytes.get(b, i), d)` to `BytesGetOr(b, i, d)`.
///
/// Preconditions, postconditions, preserved points and deopts are those of [`option_or`], without
/// the ones on the element type: a byte is an `Int`.
/// Measures: a loop that reads a `Bytes` one byte at a time.
pub(super) fn bytes_option_or(m: &mut Module, core_fns: &CoreFns) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |m, e| {
        rewrite_option_or(m, e, core_fns, Builtin::BytesGet, &mut changed)
    });
    LawRun {
        applied: changed,
        stats: PassStats {
            bytes_option_or: changed,
            ..PassStats::default()
        },
    }
}

/// Rewrites `match Bytes.get(b, i) { Some(x) -> …; None -> … }` to
/// `match BytesGetOr(b, i, -1) { -1 -> …; x -> … }`.
///
/// Preconditions, preserved points and deopts are those of [`array_get_match`], without the ones on
/// the element type: a byte is an `Int`. The two bodies must have one type (see [`one_type`]),
/// because the arm of `None` comes first here.
/// Postconditions: `b` and `i` are evaluated once each, in that order; the `Some` arm's body sees
/// the byte, and the `None` arm's body runs when `i < 0` or `i >= Bytes.size(b)`. The `Some`
/// wrapper is not made.
/// Measures: `Bytes.decode_utf8`, and a loop that reads a `Bytes` one byte at a time.
///
/// `core_fns` is unused: the scrutinee is recognised by its builtin.
pub(super) fn bytes_get_match(m: &mut Module, _core_fns: &CoreFns) -> LawRun {
    let mut changed = 0;
    each_body(m, &mut |m, e| {
        rewrite_get_match(m, e, Builtin::BytesGet, &mut changed)
    });
    LawRun {
        applied: changed,
        stats: PassStats {
            bytes_get_match: changed,
            ..PassStats::default()
        },
    }
}

fn rewrite_option_or(
    m: &mut Module,
    e: &mut Expr,
    core_fns: &FxHashMap<FnId, CoreFn>,
    get: Builtin,
    changed: &mut u32,
) {
    if let Some(fused) = fuse_option_or(m, e, core_fns, get) {
        *e = fused;
        *changed += 1;
    }
    // Recurse into the replacement too, so an argument that holds another match is fused on the
    // same run and a second run changes nothing.
    crate::tail::for_each_child_mut(e, &mut |c| rewrite_option_or(m, c, core_fns, get, changed));
}

/// `e` with the fused read, if it is `Option.or(get(source, i), d)`.
fn fuse_option_or(
    m: &Module,
    e: &Expr,
    core_fns: &FxHashMap<FnId, CoreFn>,
    get: Builtin,
) -> Option<Expr> {
    let Expr::Call {
        callee: Callee::Direct { f, ty_args },
        args,
        fails: false,
        suspends: false,
    } = e
    else {
        return None;
    };
    if core_fns.get(f) != Some(&CoreFn::OptionOr) || args.len() != 2 {
        return None;
    }
    // Before monomorphisation the element type is the call's single type argument. After it,
    // calls carry no type arguments (the instantiation is in the callee's identity), and the
    // element type is the callee copy's result type.
    let elem = match ty_args.as_slice() {
        [elem] => *elem,
        [] => m.functions[*f].ret,
        _ => return None,
    };
    let Expr::Builtin {
        op,
        ty_args: get_ty_args,
        args: get_args,
    } = &args[0]
    else {
        return None;
    };
    if *op != get || get_args.len() != 2 || read_elem(m, get, get_ty_args) != Some(elem) {
        return None;
    }
    Some(Expr::Builtin {
        op: if get == Builtin::BytesGet {
            Builtin::BytesGetOr
        } else {
            Builtin::ArrayGetOr
        },
        ty_args: get_ty_args.clone(),
        args: vec![get_args[0].clone(), get_args[1].clone(), args[1].clone()],
    })
}

/// The type of the element that the read `get` takes, if it is known to have a representation.
fn read_elem(m: &Module, get: Builtin, ty_args: &[TypeId]) -> Option<TypeId> {
    match (get, ty_args) {
        (Builtin::ArrayGet, &[elem]) if has_repr(m, elem) => Some(elem),
        (Builtin::BytesGet, []) => Some(TypeId::INT),
        _ => None,
    }
}

/// Whether a value of `ty` has a representation, from what a pass can know before
/// monomorphisation.
///
/// The passes run before monomorphisation, so a type parameter is still open: the instantiation
/// may be `()`, which has no representation. `ArrayGetOr` and `ArrayLoadUnchecked` produce the
/// element, and a value without representation has no destination in the Flow IR; the backends
/// reject them (or would have to drop the read). A type parameter therefore counts as having no
/// representation, whatever it is instantiated with later.
///
/// The other types without representation are those a value cannot have: `()` and `Never`.
pub(super) fn has_repr(m: &Module, ty: TypeId) -> bool {
    !matches!(m.ty(ty), Type::Unit | Type::Never | Type::Param(_))
}

fn rewrite_get_match(m: &mut Module, e: &mut Expr, get: Builtin, changed: &mut u32) {
    if fuse_get_match(m, e, get) {
        *changed += 1;
    }
    crate::tail::for_each_child_mut(e, &mut |c| rewrite_get_match(m, c, get, changed));
}

/// Rewrites `e` if it is the `match` shape on the read `get`, and returns whether it did.
fn fuse_get_match(m: &mut Module, e: &mut Expr, get: Builtin) -> bool {
    let Expr::Match { scrutinee, arms } = e else {
        return false;
    };
    if arms.len() != 2 {
        return false;
    }
    let Expr::Builtin { op, ty_args, args } = &**scrutinee else {
        return false;
    };
    if *op != get || args.len() != 2 {
        return false;
    }
    let Some(elem) = read_elem(m, get, ty_args) else {
        return false;
    };
    let Some(option) = m.option else {
        return false;
    };
    let Some((some_index, none_index, binding)) = option_arms(arms, option) else {
        return false;
    };
    if get == Builtin::BytesGet && !one_type(m, &arms[some_index].body, &arms[none_index].body) {
        return false;
    }

    // The checked shape is still there: take it apart and build the replacement.
    let Expr::Match {
        scrutinee,
        mut arms,
    } = std::mem::replace(e, Expr::Lit(Lit::Unit))
    else {
        unreachable!()
    };
    let Expr::Builtin { args, .. } = *scrutinee else {
        unreachable!()
    };
    let mut args = args.into_iter();
    let a = args.next().expect("two arguments");
    let i = args.next().expect("two arguments");
    let some_body = std::mem::replace(&mut arms[some_index].body, Expr::Lit(Lit::Unit));
    let none_body = std::mem::replace(&mut arms[none_index].body, Expr::Lit(Lit::Unit));

    if get == Builtin::BytesGet {
        *e = byte_or_none(binding, a, i, some_body, none_body);
        return true;
    }

    let array_ty = m.intern(Type::Array(elem));
    let a_local = m.local("a", array_ty);
    let i_local = m.local("i", TypeId::INT);
    let x_local = binding.unwrap_or_else(|| m.local("x", elem));

    let in_range = Expr::Binary {
        op: BinOp::And,
        ty: OpTy::Bool,
        lhs: Box::new(Expr::Binary {
            op: BinOp::Ge,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(i_local)),
            rhs: Box::new(Expr::Lit(Lit::Int(0))),
        }),
        rhs: Box::new(Expr::Binary {
            op: BinOp::Lt,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(i_local)),
            rhs: Box::new(Expr::Builtin {
                op: Builtin::ArraySize,
                ty_args: vec![elem],
                args: vec![Expr::Var(a_local)],
            }),
        }),
    };
    let load = Expr::Builtin {
        op: Builtin::ArrayLoadUnchecked,
        ty_args: vec![elem],
        args: vec![Expr::Var(a_local), Expr::Var(i_local)],
    };
    let then = Expr::Let {
        var: x_local,
        value: Box::new(load),
        body: Box::new(some_body),
    };
    let if_ = Expr::If {
        cond: Box::new(in_range),
        then: Box::new(then),
        else_: Box::new(none_body),
    };
    *e = Expr::Let {
        var: a_local,
        value: Box::new(a),
        body: Box::new(Expr::Let {
            var: i_local,
            value: Box::new(i),
            body: Box::new(if_),
        }),
    };
    true
}

/// Whether the bodies of two arms have the same type, or one of them never returns. The type of a
/// `match` is that of its first arm that returns ([`crate::Typer`]), so only then is it the same in
/// either order. Two functions of which one may fail or suspend have different types, and a call of
/// the `match` looks for a failure only when its type has one.
fn one_type(m: &Module, a: &Expr, b: &Expr) -> bool {
    let mut typer = crate::Typer::new(m);
    let (a, b) = (typer.type_of(a), typer.type_of(b));
    a == b || a == TypeId::NEVER || b == TypeId::NEVER
}

/// `match BytesGetOr(b, i, -1) { -1 -> none; x -> some }`: no byte is negative. It has one node
/// more than the `match` it replaces, so a small function that reads a byte is still expanded (δ).
fn byte_or_none(x: Option<Local>, b: Expr, i: Expr, some: Expr, none: Expr) -> Expr {
    let arm = |pat, body| Arm {
        pat,
        guard: None,
        body,
    };
    Expr::Match {
        scrutinee: Box::new(Expr::Builtin {
            op: Builtin::BytesGetOr,
            ty_args: Vec::new(),
            args: vec![b, i, Expr::Lit(Lit::Int(-1))],
        }),
        arms: vec![
            arm(Pat::Lit(Lit::Int(-1)), none),
            arm(x.map_or(Pat::Wild, Pat::Bind), some),
        ],
    }
}

/// The indices of the `Some` and `None` arms and the local the `Some` field binds (`None` for
/// `Some(_)`), or `None` if the two patterns are not exactly one of each, unguarded.
fn option_arms(arms: &[Arm], option: EnumId) -> Option<(usize, usize, Option<Local>)> {
    let mut some = None;
    let mut none = None;
    for (index, arm) in arms.iter().enumerate() {
        if arm.guard.is_some() {
            return None;
        }
        let Pat::Ctor { ctor, fields } = &arm.pat else {
            return None;
        };
        if ctor.enum_id != option {
            return None;
        }
        match ctor.variant {
            OPTION_SOME if fields.len() == 1 => {
                let binding = match &fields[0] {
                    Pat::Bind(l) => Some(*l),
                    Pat::Wild => None,
                    _ => return None,
                };
                if some.replace((index, binding)).is_some() {
                    return None;
                }
            }
            OPTION_NONE if fields.is_empty() => {
                if none.replace(index).is_some() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let (some_index, binding) = some?;
    Some((some_index, none?, binding))
}
