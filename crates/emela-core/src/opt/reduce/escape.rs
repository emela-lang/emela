//! Elimination of an `escape` whose failures are all decided at compile time.
//!
//! ```text
//! if c { x } else { fail E(v) } escape { E(y) -> e }   becomes
//! if c { x } else { match E(v) { E(y) -> e } }
//! ```
//!
//! A guard puts its failure in the value of a `let`. What follows moves into the one branch that
//! returns, so that the failure is in tail position:
//!
//! ```text
//! let x = if c { a } else { fail v }; k   becomes   if c { let x = a; k } else { fail v }
//! ```
//!
//! # Contract
//!
//! ```text
//! Rule ID: escape
//! Theory: case-of-known-constructor for the failure channel, with the arms commuted into the
//!         tail positions of the body
//! Equation: C[fail v] escape { arms } → C[match v { arm }], where `arm` is the first arm that
//!           catches `v`; C[fail v] if no arm does.
//!           let x = B[a] in k → B[let x = a in k], in the body of such an `escape`
//! Preconditions: every failure of the body is a `Fail` in tail position (through `let`, `if` and
//!                `match` only) whose operand cannot fail and has a known error type. The value of
//!                a `let` that may fail is B[a]: a cannot fail, and every other branch of B has the
//!                type `Never`. k does not read the variables that B binds, because only branches
//!                of one choice may bind the same local. The arms
//!                above the selected one are for other errors. The selected arm has no guard, and
//!                its fields are `Pat::Wild` or `Pat::Bind`. An arm selected more than once has at
//!                most `MAX_SHARED_ARM_NODES` nodes. The body and the selected arms have the type
//!                of the `escape`, or never return.
//! Postconditions: the `escape` is gone. Each copy of an arm has fresh locals.
//! Preserves: evaluation order, effects, failures and suspension points. Nothing of the body runs
//!            after a failure in tail position, and drop points of values used on the taken path
//!            are preserved (a value read only in an unselected arm may drop earlier, which is
//!            unobservable under `[dyn.memory]`).
//! Deopt: one failure that does not meet the preconditions keeps the whole `escape`: an arm left
//!        inside it would have its own failures caught.
//! Budget: `MAX_SHARED_ARM_NODES`.
//! Measures: [`crate::opt::Stats::escape`]; the local handling of a small check that δ copied.
//! ```
//!
//! A `loop` in the body is not looked through: the `Recur` of an arm belongs to the loop around the
//! `escape`. Neither is a `with`, whose release runs before the arm, nor a lambda, whose failures
//! are its caller's.

use crate::ir::{Arm, EnumId, Expr, Lit, Module, Pat, Type, TypeId};
use crate::opt::analysis::effect;
use crate::opt::{RuleStats, each_body, reduce::subst};

/// The most nodes of an arm that is copied to more than one failure. A larger arm keeps the
/// `escape`, which is what the failures share.
const MAX_SHARED_ARM_NODES: u32 = 8;

/// Removes every `escape` whose failures are all decided.
pub(in crate::opt) fn escape(m: &mut Module) -> RuleStats {
    let mut stats = RuleStats::default();
    each_body(m, &mut |m, body| rewrite(m, body, &mut stats));
    stats
}

fn rewrite(m: &mut Module, e: &mut Expr, stats: &mut RuleStats) {
    crate::tail::for_each_child_mut(e, &mut |child| rewrite(m, child, stats));
    if !matches!(e, Expr::Escape { .. }) {
        return;
    }
    if !decided(m, e) {
        stats.deopt += 1;
        return;
    }
    let Expr::Escape { mut body, arms } = std::mem::replace(e, Expr::Lit(Lit::Unit)) else {
        unreachable!("the shape was checked")
    };
    inline_arms(m, &mut body, &arms);
    *e = *body;
    stats.applied += 1;
}

/// Whether the `escape` at `e` meets the preconditions of the rule.
fn decided(m: &Module, e: &Expr) -> bool {
    let Expr::Escape { body, arms } = e else {
        return false;
    };
    let mut selected = vec![0; arms.len()];
    if !select_arms(m, body, arms, &mut selected) {
        return false;
    }
    let mut typer = crate::Typer::new(m);
    let ty = typer.type_of(e);
    let mut same = typer.type_of(body) == ty;
    for (arm, &uses) in arms.iter().zip(&selected).filter(|(_, uses)| **uses > 0) {
        if uses > 1 && subst::size(&arm.body) > MAX_SHARED_ARM_NODES {
            return false;
        }
        // The type of a branch is that of its first arm that returns, and two function types may
        // differ only in whether they fail.
        match typer.type_of(&arm.body) {
            TypeId::NEVER => {}
            arm_ty if arm_ty == ty => same = true,
            _ => return false,
        }
    }
    same
}

/// Counts in `selected` how often each arm catches a failure of `e`. False if a failure is not in
/// tail position or its arm is not known.
fn select_arms(m: &Module, e: &Expr, arms: &[Arm], selected: &mut [u32]) -> bool {
    match e {
        Expr::Fail(value) => {
            if may_fail(m, value) {
                return false;
            }
            match error_type(m, value).map(|error| select(arms, error)) {
                Some(Selected::Arm(index)) => {
                    selected[index] += 1;
                    true
                }
                Some(Selected::Uncaught) => true,
                Some(Selected::Unknown) | None => false,
            }
        }
        Expr::Let { value, body, .. } => {
            (!may_fail(m, value) || can_lift(m, value) && select_arms(m, value, arms, selected))
                && select_arms(m, body, arms, selected)
        }
        Expr::If { cond, then, else_ } => {
            !may_fail(m, cond)
                && select_arms(m, then, arms, selected)
                && select_arms(m, else_, arms, selected)
        }
        Expr::Match {
            scrutinee,
            arms: branches,
        } => {
            !may_fail(m, scrutinee)
                && branches.iter().all(|branch| {
                    branch.guard.as_ref().is_none_or(|g| !may_fail(m, g))
                        && select_arms(m, &branch.body, arms, selected)
                })
        }
        _ => !may_fail(m, e),
    }
}

fn may_fail(m: &Module, e: &Expr) -> bool {
    effect::of_expr(m, e).may_fail
}

fn never(m: &Module, e: &Expr) -> bool {
    crate::Typer::new(m).type_of(e) == TypeId::NEVER
}

/// Whether [`lift`] can move what follows `value` into the one branch of it that returns.
fn can_lift(m: &Module, value: &Expr) -> bool {
    if !may_fail(m, value) {
        return true;
    }
    match value {
        Expr::Let { body, .. } => can_lift(m, body),
        Expr::If { then, else_, .. } => match (never(m, then), never(m, else_)) {
            (true, false) => can_lift(m, else_),
            (false, true) => can_lift(m, then),
            _ => false,
        },
        Expr::Match { arms, .. } => {
            let mut returning = arms.iter().filter(|arm| !never(m, &arm.body));
            let (Some(arm), None) = (returning.next(), returning.next()) else {
                return false;
            };
            can_lift(m, &arm.body)
        }
        _ => false,
    }
}

/// `let x = B[a]; k` → `B[let x = a; k]`, for a value that [`can_lift`] accepted.
fn lift(m: &Module, e: &mut Expr) {
    let Expr::Let {
        var,
        mut value,
        body,
    } = std::mem::replace(e, Expr::Lit(Lit::Unit))
    else {
        unreachable!("only a `let` is lifted")
    };
    let mut at = &mut *value;
    while may_fail(m, at) {
        at = match at {
            Expr::Let { body, .. } => body,
            Expr::If { then, else_, .. } if never(m, then) => else_,
            Expr::If { then, .. } => then,
            Expr::Match { arms, .. } => {
                let returning = arms.iter_mut().find(|arm| !never(m, &arm.body));
                &mut returning.expect("`can_lift` found it").body
            }
            _ => unreachable!("`can_lift` checked the shape"),
        };
    }
    *at = Expr::Let {
        var,
        value: Box::new(std::mem::replace(at, Expr::Lit(Lit::Unit))),
        body,
    };
    *e = *value;
}

/// The error a failure with `value` raises, if its type says it.
fn error_type(m: &Module, value: &Expr) -> Option<EnumId> {
    let mut typer = crate::Typer::new(m);
    let ty = typer.type_of(value);
    match typer.ty(ty) {
        Type::Enum(id, _) if m.enums[*id].error => Some(*id),
        _ => None,
    }
}

/// What the arms of an `escape` do with an error.
enum Selected {
    Arm(usize),
    /// No arm is for the error, so the failure propagates.
    Uncaught,
    /// It depends on the fields of the error.
    Unknown,
}

fn select(arms: &[Arm], error: EnumId) -> Selected {
    for (index, arm) in arms.iter().enumerate() {
        let decided = match &arm.pat {
            // An error has one constructor.
            Pat::Ctor { ctor, .. } if ctor.enum_id != error => continue,
            Pat::Ctor { fields, .. } => fields
                .iter()
                .all(|field| matches!(field, Pat::Wild | Pat::Bind(_))),
            Pat::Wild => true,
            _ => false,
        };
        return if decided && arm.guard.is_none() {
            Selected::Arm(index)
        } else {
            Selected::Unknown
        };
    }
    Selected::Uncaught
}

/// Replaces the failures that [`select_arms`] found by a copy of their arm.
fn inline_arms(m: &mut Module, e: &mut Expr, arms: &[Arm]) {
    // Before the arms of the value are inlined: a branch that fails has the type `Never` until then.
    while matches!(e, Expr::Let { value, .. } if may_fail(m, value)) {
        lift(m, e);
    }
    match e {
        Expr::Fail(value) => {
            let error = error_type(m, value).expect("`select_arms` knew the error");
            let Selected::Arm(index) = select(arms, error) else {
                return;
            };
            let value = std::mem::replace(value, Box::new(Expr::Lit(Lit::Unit)));
            let mut arm = arms[index].clone();
            *e = if matches!(arm.pat, Pat::Wild) {
                subst::freshen(m, &mut arm.body);
                let ty = m.enum_type(error, Vec::new());
                Expr::Let {
                    var: subst::fresh(m, "t", ty),
                    value,
                    body: Box::new(arm.body),
                }
            } else {
                let mut caught = Expr::Match {
                    scrutinee: Box::new(Expr::Lit(Lit::Unit)),
                    arms: vec![arm],
                };
                subst::freshen(m, &mut caught);
                if let Expr::Match { scrutinee, .. } = &mut caught {
                    *scrutinee = value;
                }
                caught
            };
        }
        Expr::Let { body, .. } => inline_arms(m, body, arms),
        Expr::If { then, else_, .. } => {
            inline_arms(m, then, arms);
            inline_arms(m, else_, arms);
        }
        Expr::Match { arms: branches, .. } => {
            for branch in branches {
                inline_arms(m, &mut branch.body, arms);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{
        self, arm, arm_if, bin, ctor, fail, if_, int, lambda, let_, match_, p_ctor, var,
    };
    use crate::intrinsics::Builtin;
    use crate::ir::{BinOp, CtorRef, EnumDef, FnId, FnType, Local, OpTy, VariantDef};

    fn add(a: Expr, b: Expr) -> Expr {
        bin(BinOp::Add, OpTy::Int, a, b)
    }

    /// A module with `error A(n: Int)` and `error B(n: Int)`, and the parameters of the function
    /// under test.
    struct Fixture {
        m: Module,
        f: FnId,
        a: CtorRef,
        b: CtorRef,
        c: Local,
        x: Local,
    }

    impl Fixture {
        fn new() -> Self {
            let mut m = Module::new();
            let [a, b] = ["A", "B"].map(|name| CtorRef {
                enum_id: m.add_enum(EnumDef {
                    name: name.to_owned(),
                    params: 0,
                    variants: vec![VariantDef::named(name, vec![("n", TypeId::INT)])],
                    error: true,
                    external: false,
                }),
                variant: 0,
            });
            let c = m.local("c", TypeId::BOOL);
            let x = m.local("x", TypeId::INT);
            let f = m.declare("f", true);
            Fixture { m, f, a, b, c, x }
        }

        fn error(&self, error: CtorRef) -> Expr {
            ctor(error, vec![var(self.x)])
        }

        /// `if c { x } else { failure }`.
        fn body(&self, failure: Expr) -> Expr {
            if_(var(self.c), var(self.x), failure)
        }

        /// Runs the rule on `body` as the body of a function that returns an Int.
        fn run(&mut self, body: Expr) -> (RuleStats, Expr) {
            let f = self.f;
            self.m.define(f, vec![self.c, self.x], TypeId::INT, body);
            let stats = escape(&mut self.m);
            crate::ir::verify(&self.m).expect("the rule made ill-formed IR");
            (stats, self.m.functions[f].body.clone())
        }

        fn kept(&mut self, body: Expr) {
            let (stats, after) = self.run(body.clone());
            assert_eq!((stats.applied, stats.deopt), (0, 1));
            assert_eq!(after, body);
        }
    }

    /// The first arm that catches the error is selected, also when it is `_`.
    #[test]
    fn a_failure_becomes_its_first_arm() {
        let mut t = Fixture::new();
        let n = t.m.local("n", TypeId::INT);
        let body = build::escape(
            t.body(fail(t.error(t.b))),
            vec![
                arm(p_ctor(t.a, vec![Pat::Wild]), int(1)),
                arm(p_ctor(t.b, vec![Pat::Bind(n)]), var(n)),
                arm(Pat::Wild, int(3)),
            ],
        );
        let (stats, after) = t.run(body);
        assert_eq!(stats, RuleStats::applied(1));
        let Expr::If { else_, .. } = after else {
            panic!("{after:?}")
        };
        let Expr::Match { scrutinee, arms } = *else_ else {
            panic!("{else_:?}")
        };
        assert_eq!(*scrutinee, t.error(t.b));
        let Pat::Ctor { fields, .. } = &arms[0].pat else {
            panic!("{arms:?}")
        };
        assert!(matches!((&fields[0], &arms[0].body), (Pat::Bind(p), Expr::Var(v)) if p == v));

        let wild = build::escape(
            t.body(fail(t.error(t.b))),
            vec![
                arm(Pat::Wild, int(3)),
                arm(p_ctor(t.b, vec![Pat::Wild]), int(2)),
            ],
        );
        let (_, after) = t.run(wild);
        assert!(
            matches!(&after, Expr::If { else_, .. }
                if matches!(&**else_, Expr::Let { body, .. } if **body == int(3))),
            "{after:?}"
        );
    }

    /// An error without an arm still propagates, and so does a failure of the arm itself.
    #[test]
    fn a_failure_that_is_not_caught_propagates() {
        let mut t = Fixture::new();
        let failure = fail(t.error(t.a));
        let uncaught = build::escape(
            t.body(failure.clone()),
            vec![arm(p_ctor(t.b, vec![Pat::Wild]), int(1))],
        );
        assert_eq!(t.run(uncaught).1, t.body(failure.clone()));

        let again = build::escape(
            t.body(fail(t.error(t.b))),
            vec![arm(Pat::Wild, failure.clone())],
        );
        let (_, after) = t.run(again);
        assert!(
            matches!(&after, Expr::If { else_, .. }
                if matches!(&**else_, Expr::Let { body, .. } if **body == failure)),
            "{after:?}"
        );
    }

    #[test]
    fn a_failure_out_of_tail_position_keeps_the_escape() {
        let mut t = Fixture::new();
        let failure = |t: &Fixture| t.body(fail(t.error(t.a)));
        let caught = |body| build::escape(body, vec![arm(Pat::Wild, int(1))]);

        // Both branches return: the type of the first is Int, although it panics.
        let (u, v) = (t.m.local("u", TypeId::NEVER), t.m.local("v", TypeId::INT));
        let panic = || build::builtin(Builtin::Panic, vec![build::string("no")]);
        let panics = let_(u, panic(), int(5));
        let bound = let_(v, if_(var(t.c), panics, failure(&t)), var(v));
        t.kept(caught(bound));

        // Neither branch returns: `if c { fail } else { panic }` is declined symmetrically.
        let n = t.m.local("n", TypeId::NEVER);
        let neither = let_(n, if_(var(t.c), fail(t.error(t.a)), panic()), int(1));
        t.kept(caught(neither));

        // `fail (if c { A(x) } else { fail B(x) })`: the inner failure comes first.
        let operand = if_(var(t.c), t.error(t.a), fail(t.error(t.b)));
        t.kept(caught(fail(operand)));
    }

    /// What follows a guard moves into its branch that returns, past the bindings of a copied check.
    #[test]
    fn a_failure_of_a_guard_is_lifted_out_of_its_let() {
        let mut t = Fixture::new();
        let [u, v, w] = ["u", "v", "w"].map(|name| t.m.local(name, TypeId::INT));
        let failure = || fail(t.error(t.a));
        let choose = |then, else_| {
            let arms = vec![arm(Pat::Lit(Lit::Int(0)), then), arm(Pat::Wild, else_)];
            match_(var(t.x), arms)
        };
        let next = || add(var(u), var(v));
        let guards = let_(
            u,
            if_(var(t.c), failure(), int(1)),
            let_(v, let_(w, int(2), choose(failure(), var(w))), next()),
        );
        let lifted = let_(w, int(2), choose(failure(), let_(v, var(w), next())));
        let lifted = if_(var(t.c), failure(), let_(u, int(1), lifted));
        // No arm is for the error, so only the guards change.
        let body = build::escape(guards, vec![arm(p_ctor(t.b, vec![Pat::Wild]), int(1))]);
        assert_eq!(t.run(body), (RuleStats::applied(1), lifted));
    }

    /// A failing `let` inside a `let` value lifts across both levels.
    #[test]
    fn a_nested_failing_let_lifts_repeatedly() {
        let mut t = Fixture::new();
        let (v, w) = (t.m.local("v", TypeId::INT), t.m.local("w", TypeId::INT));
        let failure = || fail(t.error(t.a));
        let inner = let_(w, if_(var(t.c), failure(), int(1)), var(w));
        let body = build::escape(
            let_(v, inner, var(v)),
            vec![arm(p_ctor(t.b, vec![Pat::Wild]), int(1))],
        );
        let lifted = if_(
            var(t.c),
            failure(),
            let_(w, int(1), let_(v, var(w), var(v))),
        );
        assert_eq!(t.run(body), (RuleStats::applied(1), lifted));
    }

    #[test]
    fn an_arm_that_depends_on_the_fields_keeps_the_escape() {
        let mut t = Fixture::new();
        for undecided in [
            arm(p_ctor(t.a, vec![Pat::Lit(Lit::Int(0))]), int(1)),
            arm_if(p_ctor(t.a, vec![Pat::Wild]), var(t.c), int(1)),
        ] {
            let body = t.body(fail(t.error(t.a)));
            t.kept(build::escape(body, vec![undecided, arm(Pat::Wild, int(2))]));
        }
    }

    /// An arm that several failures share is copied only if it is small.
    #[test]
    fn a_large_arm_is_not_copied() {
        for (failures, additions, applied) in [(2, 1, 1), (2, 4, 0), (1, 4, 1)] {
            let mut t = Fixture::new();
            let n = t.m.local("n", TypeId::INT);
            let sum = (0..additions).fold(var(n), |sum, _| add(sum, int(1)));
            let body =
                (0..failures).fold(var(t.x), |rest, _| if_(var(t.c), fail(t.error(t.a)), rest));
            let caught = build::escape(body, vec![arm(p_ctor(t.a, vec![Pat::Bind(n)]), sum)]);
            let (stats, _) = t.run(caught);
            assert_eq!(
                stats.applied, applied,
                "{failures} failures, {additions} additions"
            );
        }
    }

    /// The type of an `if` is that of its first branch, so an arm that is a function of another
    /// type would change it.
    #[test]
    fn an_arm_of_another_function_type_keeps_the_escape() {
        let mut t = Fixture::new();
        let pure = t.m.func(FnType::pure(vec![], TypeId::INT));
        let failing = t.m.func(FnType {
            fails: true,
            ..FnType::pure(vec![], TypeId::INT)
        });
        let f = t.m.local("f", failing);
        let body = if_(var(t.c), fail(t.error(t.a)), var(f));
        let caught = build::escape(body, vec![arm(Pat::Wild, lambda(vec![], pure, int(1)))]);
        assert!(!decided(&t.m, &caught));
    }

    /// The arm of an `escape` in tail position of a loop may continue the loop. It stays in tail
    /// position, and it is not moved into another loop.
    #[test]
    fn an_arm_continues_its_own_loop() {
        let mut t = Fixture::new();
        let caught = |t: &Fixture, body| {
            let next = Expr::Recur(vec![add(var(t.x), int(1))]);
            build::escape(body, vec![arm(p_ctor(t.a, vec![Pat::Wild]), next)])
        };
        let attempt = t.body(fail(t.error(t.a)));
        let v = t.m.local("v", TypeId::INT);
        let mut e = caught(&t, let_(v, attempt.clone(), var(v)));
        let mut stats = RuleStats::default();
        rewrite(&mut t.m, &mut e, &mut stats);
        assert_eq!(stats, RuleStats::applied(1));
        assert!(
            matches!(&e, Expr::If { else_, .. }
                if matches!(&**else_, Expr::Match { arms, .. }
                    if matches!(arms[0].body, Expr::Recur(_)))),
            "{e:?}"
        );

        let y = t.m.local("y", TypeId::INT);
        let inner = Expr::Loop {
            vars: vec![y],
            inits: vec![int(0)],
            body: Box::new(attempt),
        };
        assert!(!decided(&t.m, &caught(&t, inner)));
    }
}
