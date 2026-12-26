//! Loop-invariant loop variables: a loop variable that every iteration passes back unchanged is
//! not a loop variable.
//!
//! Self tail call loopification (`crate::tail`) makes every parameter of the function a loop
//! variable, and a fusion law that builds a loop chooses its variables itself. A variable that
//! every `Recur` of its loop passes back as itself keeps the value of its init through the whole
//! loop: the array of a binary search `search(a, lo, hi)` that recurses as `search(a, mid, hi)`
//! is one. A loop variable is owned by the loop in the Heap IR, so passing a borrowed value
//! through one costs a `dup` on entry and a `drop` on exit, and borrow inference cannot see that
//! the value is only read. The rewrite reads the init in place of the variable instead.
//!
//! # Contract
//!
//! ```text
//! Rule ID: loop.invariant_var
//! Theory: a loop variable rebound to itself on every iteration is a binding of its init
//! Equation: loop (x₁ = e₁, …, xₙ = eₙ) { B }
//!             → loop (x₁ = e₁, …, xᵢ₋₁ = eᵢ₋₁, xᵢ₊₁ = eᵢ₊₁, …) { B' [xᵢ := eᵢ] }
//!           when every `Recur(a₁, …, aₙ)` of the loop has aᵢ = xᵢ, and B' is B with aᵢ removed
//!           from each of them
//! Preconditions: the `Recur`s of the loop are the ones in its body outside every nested loop and
//!                lambda (a `Recur` continues the innermost enclosing loop, and a lambda body is
//!                not a tail position of the loop). eᵢ is an `Expr::Var` or a scalar literal
//!                (`Lit::Int`, `Lit::Int64`, `Lit::Bool`, `Lit::Unit`, `Lit::Float`). A variable
//!                eᵢ is bound in the same lambda as the loop, or both are outside every lambda.
//!                The top-level type of xᵢ carries no finalizer (`reduce::has_finalizer`).
//! Postconditions: xᵢ is no longer bound and no read of it is left; every read of it is eᵢ. Each
//!                 `Recur` of the loop has one argument per remaining variable, in the same order.
//!                 A loop whose variables are all invariant keeps an empty variable list. The
//!                 module stays well typed, and a second run changes nothing.
//! Preserves: evaluation order, effects, failures, suspension points, and the order and count of
//!            the releases of `with`. The removed init is a variable read or a scalar literal, so
//!            not evaluating it before the loop removes no effect, failure or defect, and the
//!            removed `Recur` argument is a read of xᵢ, which has none either. Locals are unique
//!            in a module, so no binder in B captures eᵢ. The value xᵢ held is the value of eᵢ on
//!            every iteration, so every read sees the same value. The reference the loop variable
//!            held is gone: the value's last ordinary drop may move to the end of eᵢ's scope,
//!            which changes memory use only (`[dyn.memory]`); a variable whose type has a
//!            finalizer is not rewritten, so no finalizer moves.
//! Deopt: an init that is not a variable or a scalar literal (evaluating it once before the loop
//!        is where its work happens, so it stays a loop variable); a string literal, which a copy
//!        would repeat at every read; a variable bound in an outer lambda, whose reads in the loop
//!        would become reads of a free variable (the cost described in `reduce::zeta`, "Captures
//!        and closures"); a loop variable whose type has a finalizer. As with the unswitch, a
//!        loop transformation without a flag, a refusal is not counted in `Stats::deopt`: the pass
//!        always runs, and the evidence a bundled function passes through its loop unchanged
//!        would add a refusal to almost every program and hide the deopts of the rules that the
//!        tests isolate.
//! Budget: non-increasing. Each rewrite removes one init and one argument of every `Recur` of the
//!         loop, and replaces a read with one variable or literal.
//! Measures: [`crate::opt::Stats::invariant_vars`]; the reference-count traffic of a loop that
//!           passes a borrowed array through unchanged (a binary search over a table).
//! ```
//!
//! [`invariant_vars`] runs after the fusion laws in each sweep: the loops lowering built
//! (loopification runs in lowering, and again only at the end of monomorphization) and the loops
//! the fusion laws have just built are both there, and δ, which runs next, copies the slimmer
//! loop. See [`crate::opt`].

use rustc_hash::FxHashMap;

use crate::ir::{Expr, Lit, Local, Module};
use crate::opt::reduce::subst::rename;
use crate::opt::reduce::{Owners, has_finalizer};
use crate::opt::{PassStats, each_body};

/// Removes the loop-invariant variables of every loop in every function body.
///
/// See the module docs for the contract.
pub(in crate::opt) fn invariant_vars(m: &mut Module) -> PassStats {
    let mut stats = PassStats::default();
    each_body(m, &mut |m, body| {
        let owners = Owners::of(body);
        rewrite(m, body, &owners, 0, &mut stats);
    });
    stats
}

/// Rewrites the loops in `e`, the inner ones first; `depth` is the lambda depth of `e` (see
/// [`Owners`]).
fn rewrite(m: &Module, e: &mut Expr, owners: &Owners, depth: u32, stats: &mut PassStats) {
    let inner = if matches!(e, Expr::Lambda { .. }) {
        depth + 1
    } else {
        depth
    };
    crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, owners, inner, stats));
    if let Expr::Loop { vars, inits, body } = e {
        remove_invariant(m, vars, inits, body, owners, depth, stats);
    }
}

fn remove_invariant(
    m: &Module,
    vars: &mut Vec<Local>,
    inits: &mut Vec<Expr>,
    body: &mut Expr,
    owners: &Owners,
    depth: u32,
    stats: &mut PassStats,
) {
    let mut recurs = Vec::new();
    own_recurs(body, &mut recurs);
    let invariant: Vec<bool> = vars
        .iter()
        .zip(inits.iter())
        .enumerate()
        .map(|(i, (&v, init))| {
            let unchanged = recurs
                .iter()
                .all(|args| matches!(args.get(i), Some(Expr::Var(a)) if *a == v));
            if !unchanged {
                return false;
            }
            let copyable = match init {
                Expr::Var(x) => owners.of_local(*x) == depth,
                Expr::Lit(
                    Lit::Int(_) | Lit::Int64(_) | Lit::Bool(_) | Lit::Unit | Lit::Float(_),
                ) => true,
                _ => false,
            };
            copyable && !has_finalizer(m, m.locals[v].ty)
        })
        .collect();
    if !invariant.contains(&true) {
        return;
    }
    remove_recur_args(body, &invariant);

    let mut renames: FxHashMap<Local, Local> = FxHashMap::default();
    let mut kept_vars = Vec::new();
    let mut kept_inits = Vec::new();
    for ((v, init), inv) in vars.drain(..).zip(inits.drain(..)).zip(&invariant) {
        if !inv {
            kept_vars.push(v);
            kept_inits.push(init);
            continue;
        }
        stats.invariant_vars += 1;
        match init {
            Expr::Var(x) => {
                renames.insert(v, x);
            }
            lit => replace_var(body, v, &lit),
        }
    }
    rename(body, &renames);
    *vars = kept_vars;
    *inits = kept_inits;
}

/// The argument lists of the `Recur`s that continue the loop whose body is `e`: the ones outside
/// every nested loop and lambda.
fn own_recurs<'e>(e: &'e Expr, out: &mut Vec<&'e [Expr]>) {
    match e {
        Expr::Recur(args) => out.push(args),
        Expr::Loop { .. } | Expr::Lambda { .. } => {}
        _ => e.for_each_child(&mut |c| own_recurs(c, out)),
    }
}

/// Removes the arguments at the `invariant` positions from the `Recur`s [`own_recurs`] finds.
fn remove_recur_args(e: &mut Expr, invariant: &[bool]) {
    match e {
        Expr::Recur(args) => {
            let mut keep = invariant.iter().map(|inv| !inv);
            args.retain(|_| keep.next().unwrap_or(true));
        }
        Expr::Loop { .. } | Expr::Lambda { .. } => {}
        _ => crate::tail::for_each_child_mut(e, &mut |c| remove_recur_args(c, invariant)),
    }
}

/// Replaces every read of `var` in `e` by the literal `value`.
fn replace_var(e: &mut Expr, var: Local, value: &Expr) {
    if matches!(e, Expr::Var(v) if *v == var) {
        *e = value.clone();
        return;
    }
    crate::tail::for_each_child_mut(e, &mut |c| replace_var(c, var, value));
}

#[cfg(test)]
mod tests {
    use super::invariant_vars;
    use crate::build::*;
    use crate::ir::{BinOp, Expr, FnId, Local, Module, OpTy, TypeId};

    fn recur(args: Vec<Expr>) -> Expr {
        Expr::Recur(args)
    }

    fn loop_(vars: Vec<Local>, inits: Vec<Expr>, body: Expr) -> Expr {
        Expr::Loop {
            vars,
            inits,
            body: Box::new(body),
        }
    }

    fn add(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Add, OpTy::Int, a, b)
    }

    fn lt(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Lt, OpTy::Int, a, b)
    }

    /// The variables, inits and body of the function body's loop.
    fn outer_loop(m: &Module, f: FnId) -> (&[Local], &[Expr], &Expr) {
        let Expr::Loop { vars, inits, body } = &m.functions[f].body else {
            panic!("not a loop: {:?}", m.functions[f].body);
        };
        (vars, inits, body)
    }

    fn assert_verifies(m: &Module) {
        if let Err(errors) = crate::ir::verify(m) {
            panic!("ill-typed IR: {errors:?}");
        }
    }

    /// `fn search(xs, lo, hi) = if lo < hi { let mid = lo + 1; if mid < 10 { search(xs, mid, hi) }
    /// else { search(xs, lo, mid) } } else { lo }`, loopified: both tail calls pass `xs` back
    /// unchanged, and `lo` and `hi` are each passed back unchanged by one of them only.
    fn search_module() -> (Module, FnId, [Local; 3]) {
        let mut m = Module::new();
        let list = m.list(TypeId::INT);
        let search = m.declare("search", false);
        let xs = m.local("xs", list);
        let lo = m.local("lo", TypeId::INT);
        let hi = m.local("hi", TypeId::INT);
        let mid = m.local("mid", TypeId::INT);
        let body = if_(
            lt(var(lo), var(hi)),
            let_(
                mid,
                add(var(lo), int(1)),
                if_(
                    lt(var(mid), int(10)),
                    call(search, vec![var(xs), var(mid), var(hi)]),
                    call(search, vec![var(xs), var(lo), var(mid)]),
                ),
            ),
            var(lo),
        );
        m.define(search, vec![xs, lo, hi], TypeId::INT, body);
        assert!(crate::tail::loopify_function(&mut m, search));
        (m, search, [xs, lo, hi])
    }

    #[test]
    fn a_parameter_every_tail_call_passes_back_stays_a_parameter() {
        let (mut m, search, [xs, lo, hi]) = search_module();
        assert_eq!(
            outer_loop(&m, search).0.len(),
            3,
            "loopify makes every parameter a loop variable"
        );

        let stats = invariant_vars(&mut m);
        assert_eq!(stats.invariant_vars, 1);
        assert_verifies(&m);

        // `lo` and `hi` are changed by one of the two calls each, so they stay loop variables
        // (passed back unchanged in some calls but not in others); the body reads `xs` itself.
        let (vars, inits, body) = outer_loop(&m, search);
        assert_eq!(inits, &[var(lo), var(hi)]);
        assert_eq!(vars.len(), 2);
        assert!(!vars.contains(&xs));
        let Expr::If { then, .. } = body else {
            panic!("{body:?}")
        };
        let Expr::Let { body: branch, .. } = &**then else {
            panic!("{then:?}")
        };
        let Expr::If { then, else_, .. } = &**branch else {
            panic!("{branch:?}")
        };
        assert!(matches!(&**then, Expr::Recur(args) if args.len() == 2));
        assert!(matches!(&**else_, Expr::Recur(args) if args.len() == 2));
    }

    #[test]
    fn a_varying_variable_stays_and_an_invariant_one_is_replaced_by_its_init() {
        // loop (i = 0, n = len, acc = 0) { if i < n { recur(i + 1, n, acc + i) } else { acc } }
        let mut m = Module::new();
        let f = m.declare("sum_to", false);
        let len = m.local("len", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let n = m.local("n", TypeId::INT);
        let acc = m.local("acc", TypeId::INT);
        let body = loop_(
            vec![i, n, acc],
            vec![int(0), var(len), int(0)],
            if_(
                lt(var(i), var(n)),
                recur(vec![add(var(i), int(1)), var(n), add(var(acc), var(i))]),
                var(acc),
            ),
        );
        m.define(f, vec![len], TypeId::INT, body);

        assert_eq!(invariant_vars(&mut m).invariant_vars, 1);
        assert_verifies(&m);
        let expected = loop_(
            vec![i, acc],
            vec![int(0), int(0)],
            if_(
                lt(var(i), var(len)),
                recur(vec![add(var(i), int(1)), add(var(acc), var(i))]),
                var(acc),
            ),
        );
        assert_eq!(m.functions[f].body, expected);

        // A second run changes nothing.
        assert_eq!(invariant_vars(&mut m).invariant_vars, 0);
        assert_eq!(m.functions[f].body, expected);
    }

    #[test]
    fn a_scalar_literal_init_is_substituted() {
        // loop (i = 0, step = 2) { if i < 10 { recur(i + step, step) } else { i } }
        let mut m = Module::new();
        let f = m.declare("steps", false);
        let i = m.local("i", TypeId::INT);
        let step = m.local("step", TypeId::INT);
        let body = loop_(
            vec![i, step],
            vec![int(0), int(2)],
            if_(
                lt(var(i), int(10)),
                recur(vec![add(var(i), var(step)), var(step)]),
                var(i),
            ),
        );
        m.define(f, vec![], TypeId::INT, body);

        assert_eq!(invariant_vars(&mut m).invariant_vars, 1);
        assert_verifies(&m);
        assert_eq!(
            m.functions[f].body,
            loop_(
                vec![i],
                vec![int(0)],
                if_(
                    lt(var(i), int(10)),
                    recur(vec![add(var(i), int(2))]),
                    var(i),
                ),
            )
        );
    }

    #[test]
    fn the_recurs_of_a_nested_loop_belong_to_that_loop() {
        // loop (p = a, q = b) {
        //   let t = loop (r = p, s = 5) { if r < s { recur(r + 1, s) } else { r } };
        //   if q < t { recur(p, q + 1) } else { q }
        // }
        // The inner recur passes `r + 1` at position 0, which is not `p`: it continues the inner
        // loop, so `p` is still invariant in the outer one. `s` is invariant in the inner loop,
        // and `r` varies in it.
        let mut m = Module::new();
        let f = m.declare("nested", false);
        let a = m.local("a", TypeId::INT);
        let b = m.local("b", TypeId::INT);
        let p = m.local("p", TypeId::INT);
        let q = m.local("q", TypeId::INT);
        let r = m.local("r", TypeId::INT);
        let s = m.local("s", TypeId::INT);
        let t = m.local("t", TypeId::INT);
        let inner = loop_(
            vec![r, s],
            vec![var(p), int(5)],
            if_(
                lt(var(r), var(s)),
                recur(vec![add(var(r), int(1)), var(s)]),
                var(r),
            ),
        );
        let body = loop_(
            vec![p, q],
            vec![var(a), var(b)],
            let_(
                t,
                inner,
                if_(
                    lt(var(q), var(t)),
                    recur(vec![var(p), add(var(q), int(1))]),
                    var(q),
                ),
            ),
        );
        m.define(f, vec![a, b], TypeId::INT, body);

        assert_eq!(invariant_vars(&mut m).invariant_vars, 2);
        assert_verifies(&m);
        let inner = loop_(
            vec![r],
            vec![var(a)],
            if_(lt(var(r), int(5)), recur(vec![add(var(r), int(1))]), var(r)),
        );
        assert_eq!(
            m.functions[f].body,
            loop_(
                vec![q],
                vec![var(b)],
                let_(
                    t,
                    inner,
                    if_(lt(var(q), var(t)), recur(vec![add(var(q), int(1))]), var(q),),
                ),
            )
        );
    }

    #[test]
    fn an_outer_variable_a_nested_loop_changes_stays() {
        // loop (p = a) { let t = loop (r = 0) { if r < p { recur(r + 1) } else { r } };
        //                if t < 10 { recur(p + t) } else { p } }
        // The outer loop changes `p`, so it stays, even though the inner loop only reads it.
        let mut m = Module::new();
        let f = m.declare("outer_varies", false);
        let a = m.local("a", TypeId::INT);
        let p = m.local("p", TypeId::INT);
        let r = m.local("r", TypeId::INT);
        let t = m.local("t", TypeId::INT);
        let inner = loop_(
            vec![r],
            vec![int(0)],
            if_(lt(var(r), var(p)), recur(vec![add(var(r), int(1))]), var(r)),
        );
        let body = loop_(
            vec![p],
            vec![var(a)],
            let_(
                t,
                inner,
                if_(
                    lt(var(t), int(10)),
                    recur(vec![add(var(p), var(t))]),
                    var(p),
                ),
            ),
        );
        m.define(f, vec![a], TypeId::INT, body.clone());

        assert_eq!(invariant_vars(&mut m).invariant_vars, 0);
        assert_eq!(m.functions[f].body, body);
    }

    #[test]
    fn an_init_bound_outside_the_loops_lambda_is_not_copied() {
        // fn f(n) = |x| loop (i = x, m = n) { if i < m { recur(i + 1, m) } else { i } }
        // `n` is a free variable of the lambda, so `m` stays a loop variable.
        let mut m = Module::new();
        let f = m.declare("closure", false);
        let n = m.local("n", TypeId::INT);
        let x = m.local("x", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let bound = m.local("m", TypeId::INT);
        let fn_ty = m.fn_type(vec![TypeId::INT], TypeId::INT);
        let body = lambda(
            vec![x],
            fn_ty,
            loop_(
                vec![i, bound],
                vec![var(x), var(n)],
                if_(
                    lt(var(i), var(bound)),
                    recur(vec![add(var(i), int(1)), var(bound)]),
                    var(i),
                ),
            ),
        );
        m.define(f, vec![n], fn_ty, body.clone());

        let stats = invariant_vars(&mut m);
        assert_eq!(stats.invariant_vars, 0);
        assert_eq!(stats.deopt, 0, "a refusal is not counted");
        assert_eq!(m.functions[f].body, body);
    }

    #[test]
    fn a_variable_with_a_finalizer_is_not_removed() {
        // An `Any` value is not tracked by a type, so the reference the loop variable holds stays.
        let mut m = Module::new();
        let f = m.declare("any", false);
        let a = m.local("a", TypeId::ANY);
        let n = m.local("n", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let v = m.local("v", TypeId::ANY);
        let body = loop_(
            vec![i, v],
            vec![var(n), var(a)],
            if_(
                lt(var(i), int(10)),
                recur(vec![add(var(i), int(1)), var(v)]),
                var(i),
            ),
        );
        m.define(f, vec![a, n], TypeId::INT, body.clone());

        let stats = invariant_vars(&mut m);
        assert_eq!(stats.invariant_vars, 0);
        assert_eq!(stats.deopt, 0, "a refusal is not counted");
        assert_eq!(m.functions[f].body, body);
    }

    #[test]
    fn a_non_trivial_init_stays_a_loop_variable() {
        // loop (i = 0, k = n + 1) { if i < k { recur(i + 1, k) } else { i } }: the init is
        // evaluated once, before the loop, so it is not copied into the body.
        let mut m = Module::new();
        let f = m.declare("computed", false);
        let n = m.local("n", TypeId::INT);
        let i = m.local("i", TypeId::INT);
        let k = m.local("k", TypeId::INT);
        let body = loop_(
            vec![i, k],
            vec![int(0), add(var(n), int(1))],
            if_(
                lt(var(i), var(k)),
                recur(vec![add(var(i), int(1)), var(k)]),
                var(i),
            ),
        );
        m.define(f, vec![n], TypeId::INT, body.clone());

        let stats = invariant_vars(&mut m);
        assert_eq!(stats.invariant_vars, 0);
        assert_eq!(stats.deopt, 0, "a refusal is not counted");
        assert_eq!(m.functions[f].body, body);
    }
}
