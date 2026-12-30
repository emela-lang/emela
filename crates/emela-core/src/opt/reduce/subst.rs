//! Substitution: replacing a local by a value expression, and copying a tree with fresh binders.
//!
//! Substitution is shared by the let-level rules (`zeta`, `beta`, `iota`, `delta`). It is not a
//! rule of its own: it has no counter and never walks a whole module by itself.
//!
//! # Contract
//!
//! ```text
//! Rule ID: subst (helper, not a rule)
//! Theory: substitution in the let calculus, with capture avoidance and fresh locals
//! Equation: e[x := v]
//! Preconditions: v is trivial (a literal, a variable read or a function reference), so replacing
//!                an occurrence does not move, duplicate or drop an evaluation; and v binds no
//!                local, which a copy would bind a second time. The calling rule checks both.
//! Postconditions: every free occurrence of x in e is v, and no other local changed.
//! Preserves: evaluation order, effects, failures, suspension points, drop points.
//! Deopt: none of its own.
//! Budget: the size of the expression substituted, so a rule can refuse an unbounded copy.
//! Measures: none of its own; the calling rule counts what it rewrote.
//! ```
//!
//! # Capture avoidance
//!
//! A `Local` is bound at most once in the whole module ([`crate::ir`]). A module-wide unique name
//! cannot be shadowed, so replacing reads of `x` in `e` can never be captured by a binder inside
//! `e`: such a binder would be a second binding site for a local that already has one. [`replace`]
//! needs no alpha-renaming of `e` itself, and never allocates a local.
//!
//! Copying a tree *into another context* (β, δ, the range fusion) is the other direction: the
//! copy's binders must not be the same locals as the original's, or the module would again have two
//! binding sites. [`freshen`] is that mechanism: one old→new map, because uniqueness means there is
//! no shadowing to track.
//!
//! # Status
//!
//! A1/PR-010 completes the engine: [`use_count`], [`size`], [`fresh`]/[`fresh_like`], [`rename`],
//! [`freshen`] and the exact [`is_trivial`] boundaries. The rules that use it land one at a time
//! (A2/PR-011 to A8/PR-017); nothing in the pipeline calls these helpers yet, so the output of the
//! compiler is unchanged.

use rustc_hash::FxHashMap;

use crate::ir::{
    Arm, Assert, AssertCond, Callee, Expr, Lit, Local, Module, Pat, Release, StrPart, TypeId,
    WithBind,
};

/// Bit-exact literal equality: compares `Lit::Float` by IEEE-754 bit pattern so `0.0` and `-0.0`
/// are distinct (and identical `NaN` bit patterns match).
pub fn lit_eq_exact(a: &Lit, b: &Lit) -> bool {
    match (a, b) {
        (Lit::Float(x), Lit::Float(y)) => x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

/// Recursive bit-exact structural equality on Core IR expressions.
///
/// Unlike derived [`PartialEq`], this compares `Lit::Float` via [`f64::to_bits`] everywhere inside
/// the expression tree (including patterns, arms, assertions, and subexpressions) so `0.0` and
/// `-0.0` are never conflated.
pub fn expr_eq_exact(a: &Expr, b: &Expr) -> bool {
    match a {
        Expr::Lit(la) => matches!(b, Expr::Lit(lb) if lit_eq_exact(la, lb)),
        Expr::Var(va) => matches!(b, Expr::Var(vb) if va == vb),
        Expr::Fn { f: fa, ty_args: ta } => {
            matches!(b, Expr::Fn { f: fb, ty_args: tb } if fa == fb && ta == tb)
        }
        Expr::Let {
            var: va,
            value: vala,
            body: ba,
        } => matches!(
            b,
            Expr::Let {
                var: vb,
                value: valb,
                body: bb,
            } if va == vb && expr_eq_exact(vala, valb) && expr_eq_exact(ba, bb)
        ),
        Expr::Call {
            callee: ca,
            args: aa,
            fails: fa,
            suspends: sa,
        } => matches!(
            b,
            Expr::Call {
                callee: cb,
                args: ab,
                fails: fb,
                suspends: sb,
            } if fa == fb && sa == sb && callee_eq_exact(ca, cb) && slice_eq_exact(aa, ab)
        ),
        Expr::Builtin {
            op: oa,
            ty_args: ta,
            args: aa,
        } => matches!(
            b,
            Expr::Builtin {
                op: ob,
                ty_args: tb,
                args: ab,
            } if oa == ob && ta == tb && slice_eq_exact(aa, ab)
        ),
        Expr::Ctor {
            ctor: ca,
            ty_args: ta,
            args: aa,
        } => matches!(
            b,
            Expr::Ctor {
                ctor: cb,
                ty_args: tb,
                args: ab,
            } if ca == cb && ta == tb && slice_eq_exact(aa, ab)
        ),
        Expr::Field {
            base: ba,
            ctor: ca,
            index: ia,
        } => matches!(
            b,
            Expr::Field {
                base: bb,
                ctor: cb,
                index: ib,
            } if ca == cb && ia == ib && expr_eq_exact(ba, bb)
        ),
        Expr::Tuple(aa) => matches!(b, Expr::Tuple(ab) if slice_eq_exact(aa, ab)),
        Expr::List {
            elem: ea,
            elems: esa,
            tail: ta,
        } => matches!(
            b,
            Expr::List {
                elem: eb,
                elems: esb,
                tail: tb,
            } if ea == eb
                && slice_eq_exact(esa, esb)
                && opt_expr_eq_exact(ta.as_deref(), tb.as_deref())
        ),
        Expr::If {
            cond: ca,
            then: ta,
            else_: ea,
        } => matches!(
            b,
            Expr::If {
                cond: cb,
                then: tb,
                else_: eb,
            } if expr_eq_exact(ca, cb) && expr_eq_exact(ta, tb) && expr_eq_exact(ea, eb)
        ),
        Expr::Match {
            scrutinee: sa,
            arms: aa,
        } => matches!(
            b,
            Expr::Match {
                scrutinee: sb,
                arms: ab,
            } if expr_eq_exact(sa, sb) && arms_eq_exact(aa, ab)
        ),
        Expr::Binary {
            op: oa,
            ty: ta,
            lhs: la,
            rhs: ra,
        } => matches!(
            b,
            Expr::Binary {
                op: ob,
                ty: tb,
                lhs: lb,
                rhs: rb,
            } if oa == ob && ta == tb && expr_eq_exact(la, lb) && expr_eq_exact(ra, rb)
        ),
        Expr::Unary {
            op: oa,
            ty: ta,
            operand: xa,
        } => matches!(
            b,
            Expr::Unary {
                op: ob,
                ty: tb,
                operand: xb,
            } if oa == ob && ta == tb && expr_eq_exact(xa, xb)
        ),
        Expr::Lambda {
            params: pa,
            ty: ta,
            body: ba,
            suspends: sa,
        } => matches!(
            b,
            Expr::Lambda {
                params: pb,
                ty: tb,
                body: bb,
                suspends: sb,
            } if pa == pb && ta == tb && sa == sb && expr_eq_exact(ba, bb)
        ),
        Expr::Concat(pa) => matches!(
            b,
            Expr::Concat(pb)
                if pa.len() == pb.len()
                    && pa.iter().zip(pb).all(|(x, y)| str_part_eq_exact(x, y))
        ),
        Expr::Loop {
            vars: va,
            inits: ia,
            body: ba,
        } => matches!(
            b,
            Expr::Loop {
                vars: vb,
                inits: ib,
                body: bb,
            } if va == vb && slice_eq_exact(ia, ib) && expr_eq_exact(ba, bb)
        ),
        Expr::Recur(aa) => matches!(b, Expr::Recur(ab) if slice_eq_exact(aa, ab)),
        Expr::Assert(aa) => matches!(b, Expr::Assert(ab) if assert_eq_exact(aa, ab)),
        Expr::Fail(ea) => matches!(b, Expr::Fail(eb) if expr_eq_exact(ea, eb)),
        Expr::Escape { body: ba, arms: aa } => matches!(
            b,
            Expr::Escape { body: bb, arms: ab }
                if expr_eq_exact(ba, bb) && arms_eq_exact(aa, ab)
        ),
        Expr::Use {
            ctx: ca,
            effect: ea,
        } => matches!(
            b,
            Expr::Use {
                ctx: cb,
                effect: eb,
            } if ea == eb && expr_eq_exact(ca, cb)
        ),
        Expr::Provide {
            base: ba,
            bindings: bda,
        } => matches!(
            b,
            Expr::Provide {
                base: bb,
                bindings: bdb,
            } if opt_expr_eq_exact(ba.as_deref(), bb.as_deref())
                && bda.len() == bdb.len()
                && bda
                    .iter()
                    .zip(bdb)
                    .all(|((e1, h1), (e2, h2))| e1 == e2 && expr_eq_exact(h1, h2))
        ),
        Expr::Handler {
            name: na,
            effect: ea,
            ops: oa,
        } => matches!(
            b,
            Expr::Handler {
                name: nb,
                effect: eb,
                ops: ob,
            } if na == nb && ea == eb && slice_eq_exact(oa, ob)
        ),
        Expr::With {
            binds: bda,
            body: ba,
        } => matches!(
            b,
            Expr::With {
                binds: bdb,
                body: bb,
            } if bda.len() == bdb.len()
                && bda.iter().zip(bdb).all(|(x, y)| with_bind_eq_exact(x, y))
                && expr_eq_exact(ba, bb)
        ),
        Expr::Fiber { op: oa, args: aa } => {
            matches!(b, Expr::Fiber { op: ob, args: ab } if oa == ob && slice_eq_exact(aa, ab))
        }
    }
}

fn slice_eq_exact(a: &[Expr], b: &[Expr]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| expr_eq_exact(x, y))
}

fn opt_expr_eq_exact(a: Option<&Expr>, b: Option<&Expr>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => expr_eq_exact(x, y),
        _ => false,
    }
}

fn callee_eq_exact(a: &Callee, b: &Callee) -> bool {
    match a {
        Callee::Direct { f: f1, ty_args: t1 } => {
            matches!(b, Callee::Direct { f: f2, ty_args: t2 } if f1 == f2 && t1 == t2)
        }
        Callee::Indirect(e1) => matches!(b, Callee::Indirect(e2) if expr_eq_exact(e1, e2)),
        Callee::Op {
            handler: h1,
            effect: e1,
            op: o1,
            ty_args: t1,
        } => matches!(
            b,
            Callee::Op {
                handler: h2,
                effect: e2,
                op: o2,
                ty_args: t2,
            } if e1 == e2 && o1 == o2 && t1 == t2 && expr_eq_exact(h1, h2)
        ),
    }
}

fn arms_eq_exact(a: &[Arm], b: &[Arm]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            pat_eq_exact(&x.pat, &y.pat)
                && opt_expr_eq_exact(x.guard.as_ref(), y.guard.as_ref())
                && expr_eq_exact(&x.body, &y.body)
        })
}

fn pat_eq_exact(a: &Pat, b: &Pat) -> bool {
    match a {
        Pat::Wild => matches!(b, Pat::Wild),
        Pat::Bind(la) => matches!(b, Pat::Bind(lb) if la == lb),
        Pat::Lit(la) => matches!(b, Pat::Lit(lb) if lit_eq_exact(la, lb)),
        Pat::Ctor {
            ctor: ca,
            fields: fa,
        } => matches!(
            b,
            Pat::Ctor {
                ctor: cb,
                fields: fb,
            } if ca == cb
                && fa.len() == fb.len()
                && fa.iter().zip(fb).all(|(x, y)| pat_eq_exact(x, y))
        ),
        Pat::Tuple(fa) => matches!(
            b,
            Pat::Tuple(fb)
                if fa.len() == fb.len() && fa.iter().zip(fb).all(|(x, y)| pat_eq_exact(x, y))
        ),
        Pat::List {
            elems: ea,
            rest: ra,
        } => matches!(
            b,
            Pat::List {
                elems: eb,
                rest: rb,
            } if ea.len() == eb.len()
                && ea.iter().zip(eb).all(|(x, y)| pat_eq_exact(x, y))
                && match (ra.as_deref(), rb.as_deref()) {
                    (None, None) => true,
                    (Some(x), Some(y)) => pat_eq_exact(x, y),
                    _ => false,
                }
        ),
    }
}

fn str_part_eq_exact(a: &StrPart, b: &StrPart) -> bool {
    match a {
        StrPart::Lit(sa) => matches!(b, StrPart::Lit(sb) if sa == sb),
        StrPart::Value(ea, ta) => {
            matches!(b, StrPart::Value(eb, tb) if ta == tb && expr_eq_exact(ea, eb))
        }
    }
}

fn assert_eq_exact(a: &Assert, b: &Assert) -> bool {
    a.text == b.text && a.location == b.location && assert_cond_eq_exact(&a.cond, &b.cond)
}

fn assert_cond_eq_exact(a: &AssertCond, b: &AssertCond) -> bool {
    match a {
        AssertCond::Compare {
            op: oa,
            op_ty: ota,
            ty: ta,
            lhs: la,
            rhs: ra,
        } => matches!(
            b,
            AssertCond::Compare {
                op: ob,
                op_ty: otb,
                ty: tb,
                lhs: lb,
                rhs: rb,
            } if oa == ob
                && ota == otb
                && ta == tb
                && expr_eq_exact(la, lb)
                && expr_eq_exact(ra, rb)
        ),
        AssertCond::Shown {
            cond: ca,
            op: oa,
            ty: ta,
            lhs: la,
            rhs: ra,
        } => matches!(
            b,
            AssertCond::Shown {
                cond: cb,
                op: ob,
                ty: tb,
                lhs: lb,
                rhs: rb,
            } if oa == ob
                && ta == tb
                && expr_eq_exact(ca, cb)
                && expr_eq_exact(la, lb)
                && expr_eq_exact(ra, rb)
        ),
        AssertCond::Bool(ea) => matches!(b, AssertCond::Bool(eb) if expr_eq_exact(ea, eb)),
    }
}

fn with_bind_eq_exact(a: &WithBind, b: &WithBind) -> bool {
    a.var == b.var
        && expr_eq_exact(&a.value, &b.value)
        && release_eq_exact(a.release.as_ref(), b.release.as_ref())
}

fn release_eq_exact(a: Option<&Release>, b: Option<&Release>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(ra), Some(rb)) => {
            ra.handler == rb.handler && ra.mark == rb.mark && expr_eq_exact(&ra.body, &rb.body)
        }
        _ => false,
    }
}

/// Whether `e` may be evaluated more than once without changing the observable behaviour.
///
/// A literal, a variable read, a function reference and making a lambda have no effect, cannot
/// fail, cannot suspend and cannot raise a defect: at most they allocate. So may a tuple, list or
/// constructor whose elements all are, a field read of such a base, and a string concatenation of
/// literal text only.
///
/// Everything else is not trivial. A call, builtin, assertion, `fail`, `if`, `match`, `escape`,
/// `with`, handler, `provide`, `use`, fiber operation, `loop` and `recur` can have an effect, fail,
/// suspend or diverge. An operator can raise a defect (`Div` or `Rem` by zero) or short-circuit its
/// right side, so every `Binary` and `Unary` stays non-trivial even when its operands are literals.
/// Dropping or duplicating any of them changes what the program does, not only its memory use.
pub fn is_trivial(e: &Expr) -> bool {
    match e {
        Expr::Lit(_) | Expr::Var(_) | Expr::Fn { .. } | Expr::Lambda { .. } => true,
        Expr::Tuple(es) | Expr::Ctor { args: es, .. } => es.iter().all(is_trivial),
        Expr::List { elems, tail, .. } => {
            elems.iter().all(is_trivial) && tail.as_deref().is_none_or(is_trivial)
        }
        Expr::Field { base, .. } => is_trivial(base),
        Expr::Concat(parts) => parts.iter().all(|p| matches!(p, StrPart::Lit(_))),
        _ => false,
    }
}

/// Whether `e` is an atom: a variable or a scalar literal. Reading one again costs nothing and
/// repeats no text, so an atom may take the place of a variable that is bound to it.
pub fn is_atom(e: &Expr) -> bool {
    match e {
        Expr::Var(_) => true,
        Expr::Lit(lit) => !matches!(lit, Lit::String(_)),
        _ => false,
    }
}

/// Calls `f` with every local that `e` itself binds. What the children of `e` bind is not visited.
pub fn for_each_binder(e: &Expr, f: &mut impl FnMut(Local)) {
    match e {
        Expr::Let { var, .. } => f(*var),
        Expr::Lambda { params, .. } => params.iter().for_each(|&p| f(p)),
        Expr::Loop { vars, .. } => vars.iter().for_each(|&x| f(x)),
        Expr::With { binds, .. } => binds.iter().for_each(|b| f(b.var)),
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            arms.iter().for_each(|arm| for_each_bound(&arm.pat, f));
        }
        _ => {}
    }
}

/// Calls `f` with every local that `p` binds.
pub fn for_each_bound(p: &Pat, f: &mut impl FnMut(Local)) {
    match p {
        Pat::Bind(x) => f(*x),
        Pat::Ctor { fields: parts, .. } | Pat::Tuple(parts) => {
            parts.iter().for_each(|p| for_each_bound(p, f));
        }
        Pat::List { elems, rest } => {
            elems.iter().for_each(|p| for_each_bound(p, f));
            if let Some(rest) = rest {
                for_each_bound(rest, f);
            }
        }
        Pat::Wild | Pat::Lit(_) => {}
    }
}

/// The number of expression nodes in `e` (patterns are not counted).
///
/// This is the size measure the β and δ budgets read, and the non-increase assertion of the rules
/// that must not grow the program.
pub fn size(e: &Expr) -> u32 {
    let mut count = 1;
    e.for_each_child(&mut |c| count += size(c));
    count
}

/// The number of free occurrences of `var` in `e`.
///
/// Locals are unique in a module (`crate::ir`), so a binder of the same [`Local`] cannot occur
/// inside `e`; every occurrence is free. Binder positions (`let`, `loop`, lambda parameters,
/// pattern binds, `with`) are not `Expr::Var` nodes, so they are not counted. The count is the
/// use analysis's ([`crate::opt::analysis::uses::of_expr`]), which the reductions build on.
pub fn use_count(e: &Expr, var: Local) -> u32 {
    crate::opt::analysis::uses::of_expr(e, var)
}

/// A new local with the given hint and type.
pub fn fresh(m: &mut Module, hint: &str, ty: TypeId) -> Local {
    m.local(hint, ty)
}

/// A new local with the hint and type of `old`.
///
/// A copy of a tree keeps the shape and the types; only the identity of its binders changes, so
/// this is what [`freshen`] allocates for them.
pub fn fresh_like(m: &mut Module, old: Local) -> Local {
    let data = &m.locals[old];
    let (hint, ty) = (data.hint.clone(), data.ty);
    m.local(&hint, ty)
}

/// Renames the reads in `e` that the map lists; binders and unlisted locals are left alone.
///
/// This is the tree half of an alpha-renaming. [`freshen`] uses the same walk and renames the
/// binder positions too; a caller that renames a range of locals (the range fusion) only has reads
/// to change.
pub fn rename(e: &mut Expr, map: &FxHashMap<Local, Local>) {
    if let Expr::Var(l) = e {
        if let Some(&new) = map.get(l) {
            *l = new;
        }
        return;
    }
    crate::tail::for_each_child_mut(e, &mut |child| rename(child, map));
}

/// Gives every binder in `e` a fresh local and renames every read of it, so that the result can be
/// copied into another context without capturing or rebinding anything.
///
/// The binder forms are every one the Core IR has: `let`, lambda parameters, loop variables,
/// `match` and `escape` arm patterns (including nested constructor, tuple and list patterns), and
/// `with` bindings. Free locals (reads of a local not bound in `e`) stay as they are: they are still
/// in scope wherever `e` is copied, and uniqueness means no binder at the destination is the same
/// local.
///
/// Locals are globally unique, so there is nothing to shadow: one old→new map collected in a first
/// walk is the whole renaming, and a local bound inside `e` cannot occur free outside it. The walk
/// allocates one local per bound local, in pre-order, and does not change a type. Returns the
/// number of fresh locals allocated.
///
/// The exception are the two branches of a loop the unswitch has copied ([`crate::opt::r#loop`]):
/// they bind the same locals. Neither is in the scope of the other, so they share the fresh ones
/// too.
pub fn freshen(m: &mut Module, e: &mut Expr) -> u32 {
    let mut map = FxHashMap::default();
    freshen_with(m, e, &mut map);
    map.len() as u32
}

/// [`freshen`], which also renames the locals in `map` and adds the fresh ones to it: what the
/// binders of a function's parameters became in a copy of its body.
pub(in crate::opt) fn freshen_with(
    m: &mut Module,
    e: &mut Expr,
    map: &mut FxHashMap<Local, Local>,
) {
    collect_binders(m, e, map);
    if !map.is_empty() {
        freshen_tree(e, map);
    }
}

fn collect_binders(m: &mut Module, e: &Expr, map: &mut FxHashMap<Local, Local>) {
    match e {
        Expr::Let { var, .. } => bind(m, map, *var),
        Expr::Lambda { params, .. } => params.iter().for_each(|&p| bind(m, map, p)),
        Expr::Loop { vars, .. } => vars.iter().for_each(|&v| bind(m, map, v)),
        Expr::With { binds, .. } => binds.iter().for_each(|b| bind(m, map, b.var)),
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            for arm in arms {
                collect_pat_binders(m, &arm.pat, map);
            }
        }
        _ => {}
    }
    e.for_each_child(&mut |child| collect_binders(m, child, map));
}

fn collect_pat_binders(m: &mut Module, p: &Pat, map: &mut FxHashMap<Local, Local>) {
    match p {
        Pat::Bind(l) => bind(m, map, *l),
        Pat::Ctor { fields, .. } => fields.iter().for_each(|f| collect_pat_binders(m, f, map)),
        Pat::Tuple(ps) => ps.iter().for_each(|p| collect_pat_binders(m, p, map)),
        Pat::List { elems, rest } => {
            elems.iter().for_each(|p| collect_pat_binders(m, p, map));
            if let Some(rest) = rest {
                collect_pat_binders(m, rest, map);
            }
        }
        Pat::Wild | Pat::Lit(_) => {}
    }
}

/// Records the fresh local of `old`.
///
/// A local is bound at most once in a module, so a second entry is a broken module rather than a
/// shadowing that the renaming would have to resolve.
fn bind(m: &mut Module, map: &mut FxHashMap<Local, Local>, old: Local) {
    map.entry(old).or_insert_with(|| fresh_like(m, old));
}

fn freshen_tree(e: &mut Expr, map: &FxHashMap<Local, Local>) {
    match e {
        Expr::Var(l) => {
            if let Some(&new) = map.get(&*l) {
                *l = new;
            }
            return;
        }
        Expr::Let { var, .. } => rename_binder(var, map),
        Expr::Lambda { params, .. } => params.iter_mut().for_each(|p| rename_binder(p, map)),
        Expr::Loop { vars, .. } => vars.iter_mut().for_each(|v| rename_binder(v, map)),
        Expr::With { binds, .. } => binds
            .iter_mut()
            .for_each(|b| rename_binder(&mut b.var, map)),
        Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
            for arm in arms {
                freshen_pat(&mut arm.pat, map);
            }
        }
        _ => {}
    }
    crate::tail::for_each_child_mut(e, &mut |child| freshen_tree(child, map));
}

fn rename_binder(l: &mut Local, map: &FxHashMap<Local, Local>) {
    if let Some(&new) = map.get(&*l) {
        *l = new;
    }
}

fn freshen_pat(p: &mut Pat, map: &FxHashMap<Local, Local>) {
    match p {
        Pat::Bind(l) => rename_binder(l, map),
        Pat::Ctor { fields, .. } => fields.iter_mut().for_each(|f| freshen_pat(f, map)),
        Pat::Tuple(ps) => ps.iter_mut().for_each(|p| freshen_pat(p, map)),
        Pat::List { elems, rest } => {
            elems.iter_mut().for_each(|p| freshen_pat(p, map));
            if let Some(rest) = rest {
                freshen_pat(rest, map);
            }
        }
        Pat::Wild | Pat::Lit(_) => {}
    }
}

/// Replaces every read of `var` in `e` by `value`, an expression that the caller knows it may copy:
/// no program can observe that it is evaluated again, and it binds no local.
///
/// `()` stands for an evidence table where the callee uses none (`crate::ir::verify`), but it is no
/// table to extend: a `provide` whose base becomes `()` extends the empty table instead.
pub(in crate::opt) fn replace(e: &mut Expr, var: Local, value: &Expr) {
    if matches!(e, Expr::Var(v) if *v == var) {
        *e = value.clone();
        return;
    }
    if let Expr::Provide { base, .. } = e
        && matches!(value, Expr::Lit(Lit::Unit))
        && matches!(base.as_deref(), Some(Expr::Var(v)) if *v == var)
    {
        *base = None;
    }
    crate::tail::for_each_child_mut(e, &mut |child| replace(child, var, value));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Arm, BinOp, Callee, Lit, OpTy};

    /// `let var = value; body`.
    fn let_(var: Local, value: Expr, body: Expr) -> Expr {
        Expr::Let {
            var,
            value: Box::new(value),
            body: Box::new(body),
        }
    }

    /// `lhs + rhs`, an operator that is not trivial.
    fn add(lhs: Expr, rhs: Expr) -> Expr {
        Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        }
    }

    /// A call to a fresh function, which may have an effect or fail.
    fn call(m: &mut Module) -> Expr {
        let f = m.declare("f", false);
        Expr::Call {
            callee: Callee::Direct {
                f,
                ty_args: Vec::new(),
            },
            args: Vec::new(),
            fails: false,
            suspends: false,
        }
    }

    /// `uses` counts reads, and a binder is not one: the variable of a `let` is a definition.
    #[test]
    fn use_count_counts_reads_and_not_binders() {
        let mut m = Module::new();
        let x = m.local("x", TypeId::INT);
        let y = m.local("y", TypeId::INT);
        let other = m.local("other", TypeId::INT);
        let e = let_(
            y,
            Expr::Var(x),
            Expr::Tuple(vec![Expr::Var(x), Expr::Var(y)]),
        );
        assert_eq!(use_count(&e, x), 2, "the value and the first element");
        assert_eq!(use_count(&e, y), 1, "only the read, not the binder");
        assert_eq!(use_count(&e, other), 0);
    }

    /// `replace` replaces the reads and leaves the binding alone: locals are unique, so a read is
    /// the only place the replacement can go.
    #[test]
    fn replace_replaces_reads_only() {
        let mut m = Module::new();
        let x = m.local("x", TypeId::INT);
        let y = m.local("y", TypeId::INT);
        let mut e = add(Expr::Var(x), Expr::Var(x));
        replace(&mut e, x, &Expr::Var(y));
        assert_eq!(use_count(&e, x), 0);
        assert_eq!(use_count(&e, y), 2);

        // The binder is not a read, so substituting the bound variable cannot capture the binder.
        let mut binder = let_(x, Expr::Lit(Lit::Int(0)), Expr::Var(x));
        replace(&mut binder, x, &Expr::Lit(Lit::Int(1)));
        let Expr::Let { var, value, body } = &binder else {
            panic!("the binding stayed a binding");
        };
        assert_eq!(*var, x);
        assert!(matches!(**value, Expr::Lit(Lit::Int(0))));
        assert!(matches!(**body, Expr::Lit(Lit::Int(1))));
    }

    /// `()` passed for an evidence table is no table to extend: `provide(ev; h)` becomes
    /// `provide(; h)`, which has no base.
    #[test]
    fn a_unit_table_is_no_base_of_a_provide() {
        let mut m = Module::new();
        let ev = m.local("ev", TypeId::EVIDENCE);
        let mut e = Expr::Provide {
            base: Some(Box::new(Expr::Var(ev))),
            bindings: Vec::new(),
        };
        replace(&mut e, ev, &Expr::Lit(Lit::Unit));
        assert!(matches!(e, Expr::Provide { base: None, .. }), "{e:?}");
    }

    /// The boundaries `is_trivial` is trusted for.
    #[test]
    fn is_trivial_boundaries() {
        let mut m = Module::new();
        assert!(!is_trivial(&call(&mut m)), "a call");
        assert!(
            is_trivial(&Expr::Ctor {
                ctor: m.some_ctor(),
                ty_args: vec![TypeId::INT],
                args: vec![Expr::Lit(Lit::Int(1))],
            }),
            "a constructor of a trivial element"
        );
        assert!(
            !is_trivial(&Expr::Binary {
                op: BinOp::Div,
                ty: OpTy::Int,
                lhs: Box::new(Expr::Lit(Lit::Int(1))),
                rhs: Box::new(Expr::Lit(Lit::Int(0))),
            }),
            "a division"
        );
        let ty = m.fn_type(Vec::new(), TypeId::INT);
        assert!(
            is_trivial(&Expr::Lambda {
                params: Vec::new(),
                ty,
                body: Box::new(Expr::Lit(Lit::Int(1))),
                suspends: false,
            }),
            "a lambda"
        );
        let base = m.local("x", TypeId::INT);
        assert!(
            is_trivial(&Expr::Field {
                base: Box::new(Expr::Var(base)),
                ctor: m.some_ctor(),
                index: 0,
            }),
            "a field of a trivial base"
        );
        assert!(
            is_trivial(&Expr::Concat(vec![
                StrPart::Lit("a".to_owned()),
                StrPart::Lit("b".to_owned()),
            ])),
            "a concatenation of literals"
        );
        assert!(
            !is_trivial(&Expr::Concat(vec![
                StrPart::Lit("a".to_owned()),
                StrPart::Value(Expr::Var(base), TypeId::INT),
            ])),
            "a concatenation with a value"
        );
    }

    /// `size` counts expression nodes: a leaf is one, and each operand adds its own tree.
    #[test]
    fn size_counts_nodes() {
        let mut m = Module::new();
        let x = m.local("x", TypeId::INT);
        assert_eq!(size(&Expr::Lit(Lit::Int(1))), 1);
        assert_eq!(size(&add(Expr::Var(x), Expr::Lit(Lit::Int(1)))), 3);
        assert_eq!(
            size(&let_(x, Expr::Lit(Lit::Int(1)), Expr::Var(x))),
            3,
            "the binding, its value and the body"
        );
    }

    /// A rewrite that removes a node makes the size smaller, which is what the non-increase
    /// assertions rely on.
    #[test]
    fn a_rewrite_that_removes_a_node_decreases_the_size() {
        let mut m = Module::new();
        let x = m.local("x", TypeId::INT);
        // `let x = 1 in x + 2`, and the body alone after ζ removes the binding.
        let e = let_(
            x,
            Expr::Lit(Lit::Int(1)),
            add(Expr::Var(x), Expr::Lit(Lit::Int(2))),
        );
        let before = size(&e);
        let Expr::Let { body, .. } = &e else { panic!() };
        assert!(size(body) < before);
    }

    /// A body with every binder form the Core IR has: a `let`, a lambda parameter, a loop variable
    /// and a `match` pattern bind, nested so that all of them are in scope where they are read.
    fn body_with_every_binder(m: &mut Module) -> (Vec<Local>, Expr) {
        let x = m.local("x", TypeId::INT);
        let y = m.local("y", TypeId::INT);
        let int_fn = m.fn_type(vec![TypeId::INT], TypeId::INT);
        let h = m.local("h", int_fn);
        let p = m.local("p", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let some = m.some_ctor();
        let none = m.none_ctor();

        // `let h = |p| p + x in h(y)`
        let some_arm = Arm {
            pat: Pat::Ctor {
                ctor: some,
                fields: vec![Pat::Bind(y)],
            },
            guard: None,
            body: let_(
                h,
                Expr::Lambda {
                    params: vec![p],
                    ty: int_fn,
                    body: Box::new(add(Expr::Var(p), Expr::Var(x))),
                    suspends: false,
                },
                Expr::Call {
                    callee: Callee::Indirect(Box::new(Expr::Var(h))),
                    args: vec![Expr::Var(y)],
                    fails: false,
                    suspends: false,
                },
            ),
        };
        // `loop i = x { i }`
        let none_arm = Arm {
            pat: Pat::Ctor {
                ctor: none,
                fields: Vec::new(),
            },
            guard: None,
            body: Expr::Loop {
                vars: vec![i],
                inits: vec![Expr::Var(x)],
                body: Box::new(Expr::Var(i)),
            },
        };
        let body = let_(
            x,
            Expr::Lit(Lit::Int(0)),
            Expr::Match {
                scrutinee: Box::new(Expr::Ctor {
                    ctor: some,
                    ty_args: vec![TypeId::INT],
                    args: vec![Expr::Var(x)],
                }),
                arms: vec![some_arm, none_arm],
            },
        );
        (vec![x, y, h, p, i], body)
    }

    /// Every local the expression mentions, whether it binds or reads it.
    fn mentioned(e: &Expr) -> std::collections::HashSet<Local> {
        let mut locals = Vec::new();
        collect_mentioned(e, &mut locals);
        locals.into_iter().collect()
    }

    /// The locals the expression binds.
    fn binders(e: &Expr) -> Vec<Local> {
        let mut locals = Vec::new();
        collect_binders_in(e, &mut locals);
        locals
    }

    fn collect_binders_in(e: &Expr, locals: &mut Vec<Local>) {
        match e {
            Expr::Let { var, .. } => locals.push(*var),
            Expr::Lambda { params, .. } => locals.extend(params),
            Expr::Loop { vars, .. } => locals.extend(vars),
            Expr::With { binds, .. } => locals.extend(binds.iter().map(|b| b.var)),
            Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
                for arm in arms {
                    collect_pat_mentioned(&arm.pat, locals);
                }
            }
            _ => {}
        }
        e.for_each_child(&mut |child| collect_binders_in(child, locals));
    }

    fn collect_mentioned(e: &Expr, locals: &mut Vec<Local>) {
        match e {
            Expr::Var(l) => locals.push(*l),
            Expr::Let { var, .. } => locals.push(*var),
            Expr::Lambda { params, .. } => locals.extend(params),
            Expr::Loop { vars, .. } => locals.extend(vars),
            Expr::With { binds, .. } => locals.extend(binds.iter().map(|b| b.var)),
            Expr::Match { arms, .. } | Expr::Escape { arms, .. } => {
                for arm in arms {
                    collect_pat_mentioned(&arm.pat, locals);
                }
            }
            _ => {}
        }
        e.for_each_child(&mut |child| collect_mentioned(child, locals));
    }

    fn collect_pat_mentioned(p: &Pat, locals: &mut Vec<Local>) {
        match p {
            Pat::Bind(l) => locals.push(*l),
            Pat::Ctor { fields, .. } => {
                fields.iter().for_each(|f| collect_pat_mentioned(f, locals))
            }
            Pat::Tuple(ps) => ps.iter().for_each(|p| collect_pat_mentioned(p, locals)),
            Pat::List { elems, rest } => {
                elems.iter().for_each(|p| collect_pat_mentioned(p, locals));
                if let Some(rest) = rest {
                    collect_pat_mentioned(rest, locals);
                }
            }
            Pat::Wild | Pat::Lit(_) => {}
        }
    }

    /// Every binder gets its own fresh local, and every read of it is renamed.
    #[test]
    fn freshen_gives_every_binder_a_distinct_local() {
        let mut m = Module::new();
        let (old, mut body) = body_with_every_binder(&mut m);
        let fresh_count = freshen(&mut m, &mut body);
        assert_eq!(fresh_count, old.len() as u32, "one fresh local per binder");

        let new = binders(&body);
        assert_eq!(new.len(), old.len());
        let distinct: std::collections::HashSet<Local> = new.iter().copied().collect();
        assert_eq!(distinct.len(), new.len(), "the fresh binders are distinct");
        assert!(
            new.iter().all(|l| !old.contains(l)),
            "no binder kept its old local"
        );
        let mentioned = mentioned(&body);
        assert!(
            old.iter().all(|l| !mentioned.contains(l)),
            "no read still mentions an old local"
        );
    }

    /// Each read of a binder follows its renamed binder: the loop body still reads its loop again.
    #[test]
    fn freshen_renames_reads_with_their_binder() {
        let mut m = Module::new();
        let x = m.local("x", TypeId::INT);
        let mut body = Expr::Loop {
            vars: vec![x],
            inits: vec![Expr::Lit(Lit::Int(0))],
            body: Box::new(add(Expr::Var(x), Expr::Lit(Lit::Int(1)))),
        };
        assert_eq!(freshen(&mut m, &mut body), 1);
        let Expr::Loop { vars, body, .. } = &body else {
            panic!()
        };
        assert_ne!(vars[0], x);
        assert_eq!(use_count(body, vars[0]), 1);
        assert_eq!(use_count(body, x), 0);
    }

    /// Two copies of the same body share no binder, so neither can rebind the other's reads.
    #[test]
    fn two_freshenings_share_no_binder() {
        let mut m = Module::new();
        let (old, body) = body_with_every_binder(&mut m);
        let mut first = body.clone();
        let mut second = body;
        freshen(&mut m, &mut first);
        freshen(&mut m, &mut second);
        let first_locals = mentioned(&first);
        let second_locals = mentioned(&second);
        assert!(first_locals.is_disjoint(&second_locals));
        assert!(
            old.iter()
                .all(|l| !first_locals.contains(l) && !second_locals.contains(l))
        );
    }

    /// Two branches that bind the same local, as the unswitch leaves them, share the fresh one.
    #[test]
    fn branches_that_share_a_binder_share_the_fresh_one() {
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let x = m.local("x", TypeId::INT);
        let branch = |n| Box::new(let_(x, Expr::Lit(Lit::Int(n)), Expr::Var(x)));
        let mut body = Expr::If {
            cond: Box::new(Expr::Var(c)),
            then: branch(1),
            else_: branch(2),
        };
        assert_eq!(freshen(&mut m, &mut body), 1);
        let Expr::If { then, else_, .. } = &body else {
            unreachable!("the shape of the body does not change")
        };
        for (branch, n) in [(then, 1), (else_, 2)] {
            let Expr::Let { var, .. } = &**branch else {
                unreachable!("the shape of the branches does not change")
            };
            assert_ne!(*var, x);
            assert_eq!(
                **branch,
                let_(*var, Expr::Lit(Lit::Int(n)), Expr::Var(*var))
            );
        }
    }

    /// A freshened body is still well typed, so the copy may be placed in a module.
    #[test]
    fn a_freshened_body_is_well_typed() {
        let mut m = Module::new();
        let (_, mut body) = body_with_every_binder(&mut m);
        freshen(&mut m, &mut body);
        let g = m.declare("g", false);
        m.define(g, Vec::new(), TypeId::INT, body);
        assert_eq!(crate::ir::verify::verify(&m), Ok(()));
    }

    /// `rename` renames reads only; a binder and an unlisted local are left alone.
    #[test]
    fn rename_renames_reads_and_leaves_binders_alone() {
        let mut m = Module::new();
        let x = m.local("x", TypeId::INT);
        let y = m.local("y", TypeId::INT);
        let z = m.local("z", TypeId::INT);
        let w = m.local("w", TypeId::INT);
        let mut e = let_(x, Expr::Var(y), Expr::Var(x));
        let map = FxHashMap::from_iter([(x, z), (y, w)]);
        rename(&mut e, &map);
        let Expr::Let { var, value, body } = &e else {
            panic!()
        };
        assert_eq!(*var, x, "the binder is not a read");
        assert_eq!(**value, Expr::Var(w));
        assert_eq!(**body, Expr::Var(z));
    }

    /// `fresh_like` copies the hint and the type of the original local.
    #[test]
    fn fresh_like_copies_hint_and_type() {
        let mut m = Module::new();
        let old = m.local("value", TypeId::INT);
        let new = fresh_like(&mut m, old);
        assert_ne!(new, old);
        assert_eq!(m.locals[new].hint, "value");
        assert_eq!(m.locals[new].ty, TypeId::INT);
    }

    /// `expr_eq_exact` distinguishes signed zeros (`0.0` vs `-0.0`) anywhere inside expressions.
    #[test]
    fn expr_eq_exact_distinguishes_signed_zeros() {
        let pos = Expr::Lit(Lit::Float(0.0));
        let neg = Expr::Lit(Lit::Float(-0.0));
        assert!(!expr_eq_exact(&pos, &neg));
        assert!(expr_eq_exact(&pos, &Expr::Lit(Lit::Float(0.0))));
        assert!(expr_eq_exact(&neg, &Expr::Lit(Lit::Float(-0.0))));

        let tup_pos = Expr::Tuple(vec![pos.clone()]);
        let tup_neg = Expr::Tuple(vec![neg.clone()]);
        assert!(!expr_eq_exact(&tup_pos, &tup_neg));
        assert!(expr_eq_exact(&tup_pos, &Expr::Tuple(vec![pos])));
        assert!(expr_eq_exact(&tup_neg, &Expr::Tuple(vec![neg])));
    }
}
