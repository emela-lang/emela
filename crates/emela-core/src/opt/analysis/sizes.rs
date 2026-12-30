//! Which arrays are as long as the loop that reads them: classes of equal sizes.
//!
//! `ArrayMapRange(0, n, f)` calls `f` with every `i` from 0 up to `n`. An index test
//! `(i >= 0) && (i < Array.size(a))` in `f` is always true when `Array.size(a)` equals `n`. The
//! analysis proves such equalities from the checks the program makes before the loop.
//!
//! # Contract
//!
//! ```text
//! Analysis ID: AnalysisId::Sizes
//! Domain / lattice: a partition of the terms of one function body into classes of equal values,
//!                   with a mark on the classes known to be at least 0. A term is a value, a
//!                   literal of type Int, a field of a term or the size of a term. The finest
//!                   partition without marks is the top element: it says nothing.
//! Transfer: `let x = v` makes x the term of v when v is a variable, an Int literal, a field read
//!           or an Array.size, and a new term otherwise. ArrayMapRange(0, n, f) has the size n
//!           when n is marked, and Array.set(a, i, v) has the size of a. A test `x == y` on Int
//!           that is known to have been true joins the classes of x and y, and an order test
//!           `x < y` that is known to have been true records that order between the classes; both
//!           are taken back where the test stops holding (see "What a test says"). The counter of
//!           an `Expr::Loop` counts up from an init known to be at least 0 by one under a guard
//!           `i < bound` (see `Walk::loop_counter_of`); its term is marked at least 0.
//! Soundness: two terms in one class have the same value, and a marked class is at least 0, at
//!            every point the walk reaches with that state. Every value is immutable, so what
//!            holds when a lambda is made or a loop starts still holds inside it.
//! Deopt (unknown): a term the walk knows nothing about is alone in its class. A consumer finds no
//!                  entry in SizeFacts and keeps the test.
//! Consumers: reduce::in_range and the fusion law array_compose.
//! ```
//!
//! # Terms
//!
//! Two reads of the same field of the same value are one term, wherever they are: `a.values` in
//! the check before the loop and `a.values` in the loop are the same array. A pattern
//! `Vector(values)` reads the field too.
//!
//! The analysis knows nothing about user types. That `rows * columns` is the size of the array of
//! a matrix is a rule of the library that made the matrix, not a fact of the program, so it is
//! only known where the program tests it.
//!
//! # What a test says
//!
//! After `if x == y { … } else { e }`, x and y are equal when `e` never returns: it panics, fails,
//! or passes control on with `recur`. The branch that returns also leaves what it learned itself.
//! `!=` is the same with the branches exchanged, `&&` says both tests in the branch where it is
//! true, `||` denies both where it is false, `!` exchanges them, and `assert` is a test whose other
//! branch never returns. A test that was bound to a variable first says the same.
//!
//! What is learned in a branch, a lambda, a loop, the right side of `&&` or `||`, or a body that an
//! `escape` or a `with` guards holds only there.
//!
//! # What is reported
//!
//! [`SizeFacts::in_range`] is asked with an array and the counter of an `ArrayMapRange`. It is
//! decided with what is known when the loop starts, not with what a test inside the loop adds, so
//! the answer holds in every iteration and at every point of it. A consumer may therefore move the
//! read of the element to the start of the iteration.
//!
//! The counter of an `Expr::Loop` is decided at the read itself, with the branch the read stands
//! in: the loop's guard is part of what holds there, and only there. A pair is reported only when
//! every test or default-giving read at it was proved where it stands, so a consumer that removes
//! any of them stays sound. A load behind its own test is not decided there; the test is.
//!
//! # Not done
//!
//! Counters a loop counts down, counters bounded by another variable of the same loop (the two
//! ends of a reversal), counters whose init is a parameter of a loopified helper, and the values
//! an array holds are not tracked. A decreasing counter or a moving bound would need the order
//! facts of more than one variable of the loop; a parameter init would need what every caller
//! passes.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::intrinsics::Builtin;
use crate::ir::{
    AssertCond, BinOp, Callee, CtorRef, Expr, FnId, Lit, Local, Module, OpTy, Pat, TypeId, UnOp,
};

use super::ranges::{loop_guard, step_of};
use super::uses;
use super::{Analysis, AnalysisId, Fact};

/// What the analysis proved about one function body.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SizeFacts {
    /// `(array, index)` where `0 <= index < Array.size(array)` everywhere `index` is in scope
    /// (the counter of an `ArrayMapRange`).
    in_range: FxHashSet<(Local, Local)>,
    /// `(array, counter)` where `0 <= counter < Array.size(array)` ONLY inside the step branch
    /// of the counted `Expr::Loop` that binds `counter` (not in its exit branch, where
    /// `counter >= hi`).
    loop_step_in_range: FxHashSet<(Local, Local)>,
    /// `(array, counter)` where `0 <= counter < Array.size(array)` is already proved at the entry
    /// of `counter`'s loop body (for `ArrayMapRange`) or step branch (for a counted `Expr::Loop`),
    /// using only facts that hold before entering the body — never facts learned from guards
    /// inside the body. Safe for consumers (such as `fusion::compose`) that hoist element
    /// expressions to the start of the loop body / step branch.
    loop_entry_in_range: FxHashSet<(Local, Local)>,
    exact: FxHashSet<Local>,
}

impl SizeFacts {
    /// Whether `0 <= index < Array.size(array)` everywhere `index` is in scope (the counter of an
    /// `ArrayMapRange`).
    pub fn in_range(&self, array: Local, index: Local) -> bool {
        self.in_range.contains(&(array, index))
    }

    /// Whether `0 <= counter < Array.size(array)` inside the step branch of the counted
    /// `Expr::Loop` that binds `counter` (or everywhere `counter` is in scope).
    ///
    /// Callers must only consult this inside the step branch of `counter`'s loop, never in its
    /// exit branch. This may rely on guards inside the step branch and must NOT be used to hoist
    /// expressions to the start of the step branch; use [`Self::in_loop_entry_range`] for that.
    pub fn in_step_range(&self, array: Local, counter: Local) -> bool {
        self.in_range.contains(&(array, counter))
            || self.loop_step_in_range.contains(&(array, counter))
    }

    /// Whether `0 <= counter < Array.size(array)` holds unconditionally at the entry of
    /// `counter`'s loop body (`ArrayMapRange`) or step branch (counted `Expr::Loop`), without
    /// relying on any condition inside that body.
    pub fn in_loop_entry_range(&self, array: Local, counter: Local) -> bool {
        self.loop_entry_in_range.contains(&(array, counter))
    }

    /// Whether `array` is bound to an `ArrayMapRange(0, n, f)` with `n >= 0`, so that it has
    /// exactly `n` elements.
    pub fn is_exact(&self, array: Local) -> bool {
        self.exact.contains(&array)
    }

    /// Whether nothing was proved.
    pub fn is_empty(&self) -> bool {
        self.in_range.is_empty()
            && self.loop_step_in_range.is_empty()
            && self.loop_entry_in_range.is_empty()
            && self.exact.is_empty()
    }
}

/// The analysis of sizes.
pub struct Sizes;

impl Analysis for Sizes {
    type Output = Fact<FxHashMap<FnId, SizeFacts>>;

    const ID: AnalysisId = AnalysisId::Sizes;

    /// The facts of every function. A function about which nothing was proved has empty facts, so
    /// the result is always `Known`.
    fn analyze(&self, m: &Module) -> Self::Output {
        Fact::Known(
            m.functions
                .iter()
                .map(|(f, function)| (f, of_body(m, &function.body)))
                .collect(),
        )
    }
}

/// The facts of every function of `m` (see the module contract).
pub fn analyze(m: &Module) -> Fact<FxHashMap<FnId, SizeFacts>> {
    Sizes.analyze(m)
}

/// The facts of one function body. A pass that holds the body of a function calls this.
pub fn of_body(m: &Module, body: &Expr) -> SizeFacts {
    let mut walk = Walk {
        m,
        terms: Terms::default(),
        values: FxHashMap::default(),
        tests: FxHashMap::default(),
        counters: FxHashSet::default(),
        loop_counters: FxHashSet::default(),
        active_step_bounds: FxHashMap::default(),
        asked: Vec::new(),
        entry_asked: Vec::new(),
        facts: SizeFacts::default(),
    };
    walk.expr(body);
    // A pair is globally in range when every read at it was proved: a consumer removes the test
    // at any of them, so one unproved read keeps the global fact, and with it every test at the
    // pair. A counted loop whose exit branch reads the same `(array, counter)` still records the
    // pair in `loop_step_in_range` when every read inside its step branch was proved.
    let mut proven: FxHashMap<(Local, Local), bool> = FxHashMap::default();
    let mut step_proven: FxHashMap<(Local, Local), bool> = FxHashMap::default();
    let mut entry_proven: FxHashMap<(Local, Local), bool> = FxHashMap::default();
    for asked in &walk.asked {
        let ok = asked.proven == Some(true);
        let entry = proven.entry((asked.array, asked.index)).or_insert(true);
        *entry &= ok;
        if asked.step_branch {
            let step_entry = step_proven
                .entry((asked.array, asked.index))
                .or_insert(true);
            *step_entry &= ok;
        }
    }
    for asked in &walk.entry_asked {
        let ok = asked.proven == Some(true);
        let entry = entry_proven
            .entry((asked.array, asked.index))
            .or_insert(true);
        *entry &= ok;
    }
    for (pair, ok) in proven {
        if ok {
            walk.facts.in_range.insert(pair);
        }
    }
    for (pair, ok) in step_proven {
        if ok && !walk.facts.in_range.contains(&pair) {
            walk.facts.loop_step_in_range.insert(pair);
        }
    }
    for (pair, ok) in entry_proven {
        if ok {
            walk.facts.loop_entry_in_range.insert(pair);
        }
    }
    walk.facts
}

/// Recognizes a simple 0-based (or natural-start) unit-step counted loop:
/// `loop(i = lo, ...) { if i < hi { step_branch } else { exit_branch } }`
/// (or with `hi > i`, `i >= hi`, `hi <= i`), where `hi` does not mention any loop variable,
/// `exit_branch` has no `Recur` of this loop, and every `Recur` in `step_branch` passes `i + 1`
/// at `i`'s slot.
pub(in crate::opt) fn counted_loop<'a>(
    vars: &'a [Local],
    inits: &'a [Expr],
    body: &'a Expr,
) -> Option<(Local, &'a Expr, &'a Expr, &'a Expr, &'a Expr)> {
    let Expr::If { cond, then, else_ } = body else {
        return None;
    };
    let Expr::Binary {
        op,
        ty: OpTy::Int,
        lhs,
        rhs,
    } = cond.as_ref()
    else {
        return None;
    };
    let (counter, hi, step_branch, exit_branch) = match (op, lhs.as_ref(), rhs.as_ref()) {
        (BinOp::Lt, Expr::Var(i), hi) => (*i, hi, then.as_ref(), else_.as_ref()),
        (BinOp::Gt, hi, Expr::Var(i)) => (*i, hi, then.as_ref(), else_.as_ref()),
        (BinOp::Ge, Expr::Var(i), hi) => (*i, hi, else_.as_ref(), then.as_ref()),
        (BinOp::Le, hi, Expr::Var(i)) => (*i, hi, else_.as_ref(), then.as_ref()),
        _ => return None,
    };
    let slot = vars.iter().position(|&v| v == counter)?;
    if vars.iter().any(|&v| mentions_local(hi, v)) {
        return None;
    }
    if has_own_recur(exit_branch) {
        return None;
    }
    if !every_own_recur_steps_by_one(step_branch, slot, counter) {
        return None;
    }
    Some((counter, &inits[slot], hi, step_branch, exit_branch))
}

/// Mutable variant of [`counted_loop`] returning `(counter, cond_mut, step_branch_mut, exit_branch_mut)`.
pub(in crate::opt) fn counted_loop_parts_mut<'a>(
    vars: &'a [Local],
    inits: &'a [Expr],
    body: &'a mut Expr,
) -> Option<(Local, &'a mut Expr, &'a mut Expr, &'a mut Expr)> {
    let (counter, then_is_step) = {
        let Expr::If { cond, then, else_ } = &*body else {
            return None;
        };
        let Expr::Binary {
            op,
            ty: OpTy::Int,
            lhs,
            rhs,
        } = cond.as_ref()
        else {
            return None;
        };
        let (counter, hi, step_branch, exit_branch, then_is_step) =
            match (op, lhs.as_ref(), rhs.as_ref()) {
                (BinOp::Lt, Expr::Var(i), hi) => (*i, hi, then.as_ref(), else_.as_ref(), true),
                (BinOp::Gt, hi, Expr::Var(i)) => (*i, hi, then.as_ref(), else_.as_ref(), true),
                (BinOp::Ge, Expr::Var(i), hi) => (*i, hi, else_.as_ref(), then.as_ref(), false),
                (BinOp::Le, hi, Expr::Var(i)) => (*i, hi, else_.as_ref(), then.as_ref(), false),
                _ => return None,
            };
        let slot = vars.iter().position(|&v| v == counter)?;
        if inits.get(slot).is_none()
            || vars.iter().any(|&v| mentions_local(hi, v))
            || has_own_recur(exit_branch)
            || !every_own_recur_steps_by_one(step_branch, slot, counter)
        {
            return None;
        }
        (counter, then_is_step)
    };
    let Expr::If { cond, then, else_ } = body else {
        unreachable!()
    };
    if then_is_step {
        Some((counter, cond.as_mut(), then.as_mut(), else_.as_mut()))
    } else {
        Some((counter, cond.as_mut(), else_.as_mut(), then.as_mut()))
    }
}

/// Mutable variant of [`counted_loop`] returning `(counter, step_branch_mut)` for rewriting.
pub(in crate::opt) fn counted_loop_mut<'a>(
    vars: &'a [Local],
    inits: &'a [Expr],
    body: &'a mut Expr,
) -> Option<(Local, &'a mut Expr)> {
    let (counter, _, step, _) = counted_loop_parts_mut(vars, inits, body)?;
    Some((counter, step))
}

fn mentions_local(e: &Expr, target: Local) -> bool {
    if matches!(e, Expr::Var(x) if *x == target) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= mentions_local(c, target));
    found
}

fn has_own_recur(e: &Expr) -> bool {
    match e {
        Expr::Recur(_) => true,
        Expr::Loop { inits, .. } => inits.iter().any(has_own_recur),
        Expr::Lambda { .. } => false,
        _ => {
            let mut found = false;
            e.for_each_child(&mut |c| found |= has_own_recur(c));
            found
        }
    }
}

fn every_own_recur_steps_by_one(e: &Expr, slot: usize, counter: Local) -> bool {
    match e {
        Expr::Recur(args) => matches!(
            args.get(slot),
            Some(Expr::Binary {
                op: BinOp::Add,
                ty: OpTy::Int,
                lhs,
                rhs,
            }) if matches!(
                (lhs.as_ref(), rhs.as_ref()),
                (Expr::Var(x), Expr::Lit(Lit::Int(1))) | (Expr::Lit(Lit::Int(1)), Expr::Var(x))
                    if *x == counter
            )
        ),
        Expr::Loop { inits, .. } => inits
            .iter()
            .all(|init| every_own_recur_steps_by_one(init, slot, counter)),
        Expr::Lambda { .. } => true,
        _ => {
            let mut ok = true;
            e.for_each_child(&mut |c| ok &= every_own_recur_steps_by_one(c, slot, counter));
            ok
        }
    }
}

/// Whether `e` never returns to the expression around it: it ends in a defect or a failure, or
/// passes control on with `recur`. False when that is not known.
pub(in crate::opt) fn never_returns(m: &Module, e: &Expr) -> bool {
    match e {
        Expr::Builtin {
            op: Builtin::Panic | Builtin::Todo | Builtin::AssertFail,
            ..
        }
        | Expr::Fail(_)
        | Expr::Recur(_) => true,
        Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } => m.functions[*f].ret == TypeId::NEVER,
        Expr::Let { .. } => {
            let mut e = e;
            while let Expr::Let { value, body, .. } = e {
                if never_returns(m, value) {
                    return true;
                }
                e = body;
            }
            never_returns(m, e)
        }
        Expr::If { then, else_, .. } => never_returns(m, then) && never_returns(m, else_),
        Expr::Match { arms, .. } => arms.iter().all(|arm| never_returns(m, &arm.body)),
        _ => false,
    }
}

/// A value the walk can compare with another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Term(u32);

/// A term that is made of others, so that writing it twice gives the same term.
#[derive(PartialEq, Eq, Hash)]
enum Key {
    Int(i32),
    Size(Term),
    Field(Term, CtorRef, usize),
}

/// One order fact between two terms: `from < to` when `strict`, `from <= to` otherwise.
struct Order {
    from: Term,
    to: Term,
    strict: bool,
}

/// The terms and their classes: a union-find structure whose joins can be undone.
#[derive(Default)]
struct Terms {
    /// The next term towards the representative of the class; a representative names itself.
    parent: Vec<Term>,
    /// A bound on the height of the tree under a representative.
    rank: Vec<u32>,
    /// Whether the class of a representative is known to be at least 0.
    natural: Vec<bool>,
    made: FxHashMap<Key, Term>,
    joins: Vec<Join>,
    /// The order facts recorded, in the order they were learned. A fact is read through the
    /// classes of its ends, so a join made after it still applies. Undoing takes facts back
    /// with the joins, exactly as a branch takes back what its test said only there.
    orders: Vec<Order>,
}

/// What one join changed.
struct Join {
    child: Term,
    root: Term,
    rank: u32,
    natural: bool,
}

/// A point to return to with [`Terms::undo`].
#[derive(Clone, Copy)]
struct Mark {
    joins: usize,
    orders: usize,
}

impl Terms {
    /// A new term, equal to no other.
    fn fresh(&mut self, natural: bool) -> Term {
        let t = Term(self.parent.len() as u32);
        self.parent.push(t);
        self.rank.push(0);
        self.natural.push(natural);
        t
    }

    fn make(&mut self, key: Key, natural: bool) -> Term {
        if let Some(&t) = self.made.get(&key) {
            return t;
        }
        let t = self.fresh(natural);
        self.made.insert(key, t);
        t
    }

    fn int(&mut self, n: i32) -> Term {
        self.make(Key::Int(n), n >= 0)
    }

    fn size(&mut self, array: Term) -> Term {
        self.make(Key::Size(array), true)
    }

    fn field(&mut self, base: Term, ctor: CtorRef, index: usize) -> Term {
        self.make(Key::Field(base, ctor, index), false)
    }

    /// The representative of the class of `t`. Joins go by rank, so the path is short; it is not
    /// shortened further, because a join must stay easy to undo.
    fn find(&self, mut t: Term) -> Term {
        while self.parent[t.0 as usize] != t {
            t = self.parent[t.0 as usize];
        }
        t
    }

    fn is_natural(&self, t: Term) -> bool {
        self.natural[self.find(t).0 as usize]
    }

    /// Records that `a` and `b` have the same value.
    fn join(&mut self, a: Term, b: Term) {
        let (a, b) = (self.find(a), self.find(b));
        if a == b {
            return;
        }
        let (child, root) = if self.rank[a.0 as usize] < self.rank[b.0 as usize] {
            (a, b)
        } else {
            (b, a)
        };
        let (c, r) = (child.0 as usize, root.0 as usize);
        self.joins.push(Join {
            child,
            root,
            rank: self.rank[r],
            natural: self.natural[r],
        });
        self.parent[c] = root;
        self.natural[r] |= self.natural[c];
        if self.rank[c] == self.rank[r] {
            self.rank[r] += 1;
        }
    }

    fn mark(&self) -> Mark {
        Mark {
            joins: self.joins.len(),
            orders: self.orders.len(),
        }
    }

    /// Takes back every join and order fact since `mark`. The terms made since then stay, alone
    /// in their class.
    fn undo(&mut self, mark: Mark) {
        while self.joins.len() > mark.joins {
            let Some(join) = self.joins.pop() else { break };
            let r = join.root.0 as usize;
            self.parent[join.child.0 as usize] = join.child;
            self.rank[r] = join.rank;
            self.natural[r] = join.natural;
        }
        self.orders.truncate(mark.orders);
    }

    /// Records that the value of `a` is at most the value of `b`, or below it when `strict`.
    /// Terms already known equal need no fact, and a strict fact between them would be false.
    fn le(&mut self, a: Term, b: Term, strict: bool) {
        if self.find(a) == self.find(b) {
            return;
        }
        self.orders.push(Order {
            from: a,
            to: b,
            strict,
        });
    }

    /// Whether `a <= b` follows from the order facts now recorded, through the classes of the
    /// terms. The facts are read between representatives, so a join made after a fact was
    /// recorded still carries it.
    fn prove_le(&self, a: Term, b: Term) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        a == b || self.reachable(a, b, false)
    }

    /// Whether `a < b` follows: a path from `a` to `b` of which at least one step is strict.
    /// Equal terms are never below each other.
    fn prove_lt(&self, a: Term, b: Term) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        a != b && self.reachable(a, b, true)
    }

    /// Whether `to` is reachable from `from` over the facts between representatives. With
    /// `strict`, only a path with a strict step counts.
    fn reachable(&self, from: Term, to: Term, strict: bool) -> bool {
        let mut seen: FxHashSet<(Term, bool)> = FxHashSet::default();
        let mut stack = vec![(from, false)];
        while let Some((at, was_strict)) = stack.pop() {
            if at == to && (!strict || was_strict) {
                return true;
            }
            if !seen.insert((at, was_strict)) {
                continue;
            }
            for edge in &self.orders {
                if self.find(edge.from) != at {
                    continue;
                }
                let next = self.find(edge.to);
                if next == at {
                    continue;
                }
                stack.push((next, was_strict || edge.strict));
            }
        }
        false
    }
}

/// A read of an array at a counter. What decides it depends on the counter: a counter of an
/// `ArrayMapRange` is decided when the walk is back at the start of its loop, a counter of an
/// `Expr::Loop` at the read itself, whose branch is part of what the read knows.
struct Asked {
    array: Local,
    size: Term,
    index: Local,
    counter: Term,
    /// Whether the read is in range, once decided. `None` until the loop that counts the
    /// index has been walked back to its start.
    proven: Option<bool>,
    /// Whether the read occurred inside the step branch of a recognised counted `Expr::Loop`.
    step_branch: bool,
}

/// An unchecked array load at a loop counter whose safety must be decided using only facts that
/// hold at the entry of the loop body (`ArrayMapRange`) or step branch (counted `Expr::Loop`).
struct EntryAsked {
    array: Local,
    size: Term,
    index: Local,
    counter: Term,
    proven: Option<bool>,
}

/// What kind of read asked: the bounds test itself, a load behind it, or a read that gives a
/// default instead. A load behind a test is covered by the test's own answer; deciding it where
/// it stands would read the test's own assumption back as proof.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Test,
    LoadUnchecked,
    GetOr,
}

/// The walk over one body, in evaluation order.
struct Walk<'a> {
    m: &'a Module,
    terms: Terms,
    /// The term of each local. One that has none yet gets a new term when it is read.
    values: FxHashMap<Local, Term>,
    /// The values of the locals of type Bool.
    tests: FxHashMap<Local, &'a Expr>,
    /// The counters of the enclosing `ArrayMapRange`s that start at 0 or above and whose end is a
    /// term.
    counters: FxHashSet<Term>,
    /// The counters of the enclosing `Expr::Loop`s recognised by [`Walk::loop_counter_of`]. A
    /// read at one is decided where it stands, not at the start of its loop.
    loop_counters: FxHashSet<Term>,
    /// Active counted-loop step branches: maps `counter_term -> hi_term`.
    active_step_bounds: FxHashMap<Term, Term>,
    asked: Vec<Asked>,
    entry_asked: Vec<EntryAsked>,
    facts: SizeFacts,
}

impl<'a> Walk<'a> {
    fn value(&mut self, x: Local) -> Term {
        if let Some(&t) = self.values.get(&x) {
            return t;
        }
        let t = self.terms.fresh(false);
        self.values.insert(x, t);
        t
    }

    fn bind(&mut self, x: Local, value: Option<Term>) {
        match value {
            Some(t) => {
                self.values.insert(x, t);
            }
            None => {
                self.values.remove(&x);
            }
        }
    }

    /// Walks a part of the body whose joins hold only in it.
    fn within(&mut self, f: impl FnOnce(&mut Self)) {
        let mark = self.terms.mark();
        f(self);
        self.terms.undo(mark);
    }

    /// Walks `e` and returns the term of its value, if the walk has one for it.
    fn expr(&mut self, e: &'a Expr) -> Option<Term> {
        match e {
            Expr::Let { .. } => return self.lets(e),
            Expr::If { cond, then, else_ } => return self.branches(cond, then, else_),
            Expr::Builtin { op, args, .. } => return self.builtin(*op, args),
            Expr::Binary {
                op: op @ (BinOp::And | BinOp::Or),
                lhs,
                rhs,
                ..
            } => {
                self.expr(lhs);
                self.within(|w| {
                    w.assume(lhs, *op == BinOp::And);
                    w.expr(rhs);
                });
                if let Some((Expr::Var(i), a)) = crate::opt::r#loop::in_range(e) {
                    self.ask(a, i, Ask::Test);
                }
            }
            Expr::Match { scrutinee, arms } => {
                let value = self.expr(scrutinee);
                for arm in arms {
                    self.within(|w| {
                        w.pattern(&arm.pat, value);
                        if let Some(guard) = &arm.guard {
                            w.expr(guard);
                        }
                        w.expr(&arm.body);
                    });
                }
            }
            Expr::Lambda { params, body, .. } => {
                for &p in params {
                    self.bind(p, None);
                }
                self.within(|w| {
                    w.expr(body);
                });
            }
            Expr::Loop { vars, inits, body } => {
                let init_terms: Vec<Option<Term>> =
                    inits.iter().map(|init| self.expr(init)).collect();
                let mut recognised = self.loop_counters_of(vars, inits, body);
                let counted = counted_loop(vars, inits, body);
                let mut step_counter_bound: Option<(Term, Term)> = None;
                if let Some((counter, _lo_expr, hi_expr, _step_branch, _exit_branch)) = counted {
                    let slot = vars.iter().position(|&v| v == counter).expect("in vars");
                    let hi_term = self.expr(hi_expr);
                    let term = recognised[slot].or_else(|| {
                        let lo = init_terms[slot]?;
                        let zero = self.terms.int(0);
                        if !(self.terms.is_natural(lo) || self.terms.prove_le(zero, lo)) {
                            return None;
                        }
                        hi_term?;
                        Some(self.terms.fresh(true))
                    });
                    recognised[slot] = term;
                    if let (Some(ct), Some(ht)) = (term, hi_term) {
                        step_counter_bound = Some((ct, ht));
                    }
                }
                for (x, counter) in vars.iter().zip(&recognised) {
                    match counter {
                        // A recognised counter stands for its value in any one iteration: a
                        // term known to be at least 0, and below its guard's bound in the
                        // branch that continues the loop.
                        Some(t) => {
                            self.bind(*x, Some(*t));
                            self.counters.insert(*t);
                            self.loop_counters.insert(*t);
                        }
                        // Any other variable stands for its value in any one iteration, not
                        // for its init.
                        None => self.bind(*x, None),
                    }
                }
                if let (
                    Some((_counter, _lo, _hi, step_branch, exit_branch)),
                    Expr::If { cond, then, .. },
                ) = (counted, body.as_ref())
                {
                    let step_is_then = std::ptr::eq(step_branch, then.as_ref());
                    self.within(|w| {
                        w.expr(cond);
                        w.within(|w| {
                            w.assume(cond, step_is_then);
                            let prev = step_counter_bound
                                .and_then(|(ct, ht)| w.active_step_bounds.insert(ct, ht));
                            let entry_mark = w.entry_asked.len();
                            // Wrap `step_branch` in `within` so guards and checks inside the
                            // step branch (including `if` branches and unconditional checks) are
                            // rolled back before deciding `loop_entry_in_range`.
                            w.within(|w| {
                                w.expr(step_branch);
                            });
                            if let Some((ct, ht)) = step_counter_bound {
                                for asked in &mut w.entry_asked[entry_mark..] {
                                    if asked.counter == ct && asked.proven.is_none() {
                                        asked.proven = Some(
                                            w.terms.is_natural(ct)
                                                && w.terms.prove_le(ht, asked.size),
                                        );
                                    }
                                }
                                match prev {
                                    Some(old) => {
                                        w.active_step_bounds.insert(ct, old);
                                    }
                                    None => {
                                        w.active_step_bounds.remove(&ct);
                                    }
                                }
                            }
                        });
                        w.within(|w| {
                            w.assume(cond, !step_is_then);
                            w.expr(exit_branch);
                        });
                    });
                } else {
                    self.within(|w| {
                        w.expr(body);
                    });
                }
                for counter in recognised.iter().flatten() {
                    self.counters.remove(counter);
                    self.loop_counters.remove(counter);
                }
            }
            Expr::Escape { body, arms } => {
                self.within(|w| {
                    w.expr(body);
                });
                for arm in arms {
                    self.within(|w| {
                        w.pattern(&arm.pat, None);
                        if let Some(guard) = &arm.guard {
                            w.expr(guard);
                        }
                        w.expr(&arm.body);
                    });
                }
            }
            Expr::With { binds, body } => {
                for b in binds {
                    let value = self.expr(&b.value);
                    self.bind(b.var, value);
                    if let Some(release) = &b.release {
                        self.within(|w| {
                            w.expr(&release.body);
                        });
                    }
                }
                self.within(|w| {
                    w.expr(body);
                });
            }
            Expr::Assert(assert) => {
                self.children(e);
                match &assert.cond {
                    AssertCond::Compare {
                        op,
                        op_ty,
                        lhs,
                        rhs,
                        ..
                    } => self.compare(*op, *op_ty, lhs, rhs, true),
                    AssertCond::Bool(test) => self.assume(test, true),
                    AssertCond::Shown { .. } => {}
                }
            }
            _ => self.children(e),
        }
        self.term(e)
    }

    fn children(&mut self, e: &'a Expr) {
        e.for_each_child(&mut |c| {
            self.expr(c);
        });
    }

    /// Walks a chain of `let`s in a loop, so that a long one does not deepen the stack.
    fn lets(&mut self, mut e: &'a Expr) -> Option<Term> {
        while let Expr::Let { var, value, body } = e {
            let term = self.expr(value);
            self.bind(*var, term);
            if self.m.locals[*var].ty == TypeId::BOOL {
                self.tests.insert(*var, value);
            }
            if let Expr::Builtin {
                op: Builtin::ArrayMapRange,
                args,
                ..
            } = &**value
                && self.end(args).is_some()
            {
                self.facts.exact.insert(*var);
            }
            e = body;
        }
        self.expr(e)
    }

    /// The term `n` when `args` are those of an `ArrayMapRange(0, n, f)` with `n >= 0`.
    fn end(&mut self, args: &[Expr]) -> Option<Term> {
        let [Expr::Lit(Lit::Int(0)), hi, _] = args else {
            return None;
        };
        let hi = self.term(hi)?;
        self.terms.is_natural(hi).then_some(hi)
    }

    fn builtin(&mut self, op: Builtin, args: &'a [Expr]) -> Option<Term> {
        match (op, args) {
            (Builtin::ArraySize, [a]) => {
                let a = match self.expr(a) {
                    Some(a) => a,
                    None => self.terms.fresh(false),
                };
                Some(self.terms.size(a))
            }
            (Builtin::ArraySet, [a, i, v]) => {
                let a = self.expr(a);
                self.expr(i);
                self.expr(v);
                let made = self.terms.fresh(false);
                if let Some(a) = a {
                    let (new, old) = (self.terms.size(made), self.terms.size(a));
                    self.terms.join(new, old);
                }
                Some(made)
            }
            (Builtin::ArrayMapRange, [lo, hi, f]) => {
                let lo = self.expr(lo);
                let hi = self.expr(hi);
                match f {
                    Expr::Lambda { params, body, .. } if params.len() == 1 => {
                        self.counted(params[0], lo, hi, body, false);
                    }
                    f => {
                        self.expr(f);
                    }
                }
                let made = self.terms.fresh(false);
                if let Some(n) = self.end(args) {
                    let size = self.terms.size(made);
                    self.terms.join(size, n);
                }
                Some(made)
            }
            (Builtin::ArrayLoadUnchecked, [a, i]) => {
                self.expr(a);
                self.expr(i);
                if let (Expr::Var(a), Expr::Var(i)) = (a, i) {
                    self.ask(*a, *i, Ask::LoadUnchecked);
                }
                None
            }
            (Builtin::ArrayGetOr, [a, i, d]) => {
                self.expr(a);
                self.expr(i);
                self.expr(d);
                if let (Expr::Var(a), Expr::Var(i)) = (a, i) {
                    self.ask(*a, *i, Ask::GetOr);
                }
                None
            }
            (_, args) => {
                for a in args {
                    self.expr(a);
                }
                None
            }
        }
    }

    /// Walks the body of an `ArrayMapRange(lo, hi, |i| body)` or the step branch of a counted
    /// `Expr::Loop`, and answers what was asked about `i` in it.
    ///
    /// When `loop_step_only` is true, the fact only holds inside the loop's step branch (not its
    /// exit branch, where `i >= hi`), so it is recorded in `loop_step_in_range` rather than the
    /// globally-scoped `in_range`.
    fn counted(
        &mut self,
        i: Local,
        lo: Option<Term>,
        hi: Option<Term>,
        body: &'a Expr,
        loop_step_only: bool,
    ) {
        let counter = self.terms.fresh(false);
        self.values.insert(i, counter);
        let end = match (lo, hi) {
            (Some(lo), Some(hi)) if self.terms.is_natural(lo) => Some(hi),
            _ => None,
        };
        if end.is_some() {
            self.counters.insert(counter);
        }
        self.within(|w| {
            w.expr(body);
        });
        let Some(end) = end else {
            return;
        };
        self.counters.remove(&counter);
        // The state is the one at the start of the loop again: what the reads in the body
        // asked is decided with what was known there, never with a test inside the loop. The
        // counter counts up to `end`, so the read is in range when `end` is at most the size;
        // equality is the case `prove_le` sees through one class. Reads at an outer counter
        // keep their own answer, to be decided by their loop.
        let _ = loop_step_only;
        for asked in &mut self.asked {
            if asked.counter == counter && asked.proven.is_none() {
                let proven = self.terms.prove_le(end, asked.size);
                asked.proven = Some(proven);
            }
        }
        for asked in &mut self.entry_asked {
            if asked.counter == counter && asked.proven.is_none() {
                let proven = self.terms.prove_le(end, asked.size);
                asked.proven = Some(proven);
            }
        }
    }

    /// Asks whether `i` is a position of `a`, if `i` is a counter.
    ///
    /// A counter of an `Expr::Loop` is decided here, with the branch the read stands in: its
    /// guard is part of what holds there. A load behind its own test is not recorded in `asked`
    /// for such a counter: deciding it where it stands would read the test's own assumption back
    /// as proof, and the test itself is the site a consumer rewrites. Instead, unchecked loads in a
    /// counted loop's step branch are queued in `entry_asked` and decided at the entry of the step
    /// branch after its body rolls back. A counter of an `ArrayMapRange` is decided at the start
    /// of its loop instead (see [`Walk::counted`]).
    fn ask(&mut self, a: Local, i: Local, kind: Ask) {
        let counter = self.value(i);
        if self.loop_counters.contains(&counter) {
            if kind == Ask::LoadUnchecked {
                if self.active_step_bounds.contains_key(&counter) {
                    let a_term = self.value(a);
                    let size = self.terms.size(a_term);
                    self.entry_asked.push(EntryAsked {
                        array: a,
                        size,
                        index: i,
                        counter,
                        proven: None,
                    });
                }
                return;
            }
            let a_term = self.value(a);
            let size = self.terms.size(a_term);
            let proven = self.terms.is_natural(counter) && self.terms.prove_lt(counter, size);
            self.asked.push(Asked {
                array: a,
                size,
                index: i,
                counter,
                proven: Some(proven),
                step_branch: self.active_step_bounds.contains_key(&counter),
            });
        } else if self.counters.contains(&counter) {
            let a_term = self.value(a);
            let size = self.terms.size(a_term);
            self.asked.push(Asked {
                array: a,
                size,
                index: i,
                counter,
                proven: None,
                step_branch: false,
            });
            if kind == Ask::LoadUnchecked {
                self.entry_asked.push(EntryAsked {
                    array: a,
                    size,
                    index: i,
                    counter,
                    proven: None,
                });
            }
        }
    }

    /// The recognised counters of a loop, one entry per variable: `Some(term)` for a variable
    /// the loop counts up from its init under a guard that bounds it, `None` for any other.
    fn loop_counters_of(
        &mut self,
        vars: &[Local],
        inits: &[Expr],
        body: &Expr,
    ) -> Vec<Option<Term>> {
        let mut sites = Vec::new();
        if !recur_sites(body, &mut sites) {
            return vec![None; vars.len()];
        }
        vars.iter()
            .enumerate()
            .map(|(index, &var)| {
                self.loop_counter_of(vars, index, var, inits.get(index), body, &sites)
            })
            .collect()
    }

    /// The term of `var` as a counter of this loop, when the loop's own shape proves one:
    ///
    /// - the init is at least 0, by a natural class or an order fact `0 <= init`;
    /// - the body is the let-wrapped `if` of [`super::ranges::loop_guard`] whose continuing
    ///   branch is the single `Recur` of the loop, taken exactly when `var < bound`, with a
    ///   bound that reads no variable of the loop, so the bound stands still while the loop
    ///   runs (the checks of the ranges analysis, with the bound independence widened from
    ///   the counter to every variable of the loop, because a bound on another variable that
    ///   moves would move with it);
    /// - every `Recur` argument for `var` is `var + 1` ([`step_of`]).
    ///
    /// Then `var` is at least 0 in every iteration: its values are the init and that value
    /// plus one, taken only under `var < bound`, and Int values are at most `Int::MAX`, so the
    /// plus one never wraps. The caller reads the term as natural and asks below the size
    /// with the guard's own order fact. A `<=` guard is not recognised: the counter could be
    /// `Int::MAX` there and the plus one would wrap.
    fn loop_counter_of(
        &mut self,
        vars: &[Local],
        index: usize,
        var: Local,
        init: Option<&Expr>,
        body: &Expr,
        sites: &[&[Expr]],
    ) -> Option<Term> {
        if self.m.locals[var].ty != TypeId::INT {
            return None;
        }
        let init = self.term(init?)?;
        let zero = self.terms.int(0);
        if !(self.terms.is_natural(init) || self.terms.prove_le(zero, init)) {
            return None;
        }
        if sites.len() != 1 || step_of(sites[0].get(index)?, var) != Some(1) {
            return None;
        }
        let (cond, recur_in_then) = loop_guard(body)?;
        let Expr::Binary {
            op,
            ty: OpTy::Int,
            lhs,
            rhs,
        } = cond
        else {
            return None;
        };
        let (bound, var_on_left) = if matches!(&**lhs, Expr::Var(v) if *v == var) {
            (rhs, true)
        } else if matches!(&**rhs, Expr::Var(v) if *v == var) {
            (lhs, false)
        } else {
            return None;
        };
        if vars.iter().any(|v| uses::of_expr(bound, *v) != 0) {
            return None;
        }
        let mut continues = if recur_in_then { *op } else { negate(*op) };
        if !var_on_left {
            continues = swap(continues);
        }
        if continues != BinOp::Lt {
            return None;
        }
        // A known invariant, marked natural: at least 0 in every iteration.
        Some(self.terms.fresh(true))
    }

    fn branches(&mut self, cond: &'a Expr, then: &'a Expr, else_: &'a Expr) -> Option<Term> {
        self.expr(cond);
        let other = |w: &mut Self, branch: &'a Expr, holds: bool| {
            w.within(|w| {
                w.assume(cond, holds);
                w.expr(branch);
            });
        };
        match (never_returns(self.m, then), never_returns(self.m, else_)) {
            // What comes after runs only when the returning branch did, so it keeps its joins.
            (false, true) => {
                other(self, else_, false);
                self.assume(cond, true);
                self.expr(then)
            }
            (true, false) => {
                other(self, then, true);
                self.assume(cond, false);
                self.expr(else_)
            }
            _ => {
                other(self, then, true);
                other(self, else_, false);
                None
            }
        }
    }

    /// Records what `test` being `holds` says.
    fn assume(&mut self, test: &'a Expr, holds: bool) {
        match test {
            // A false conjunction or a true disjunction tells us neither operand's value.
            Expr::Binary { op: BinOp::And, .. } if !holds => {}
            Expr::Binary { op: BinOp::Or, .. } if holds => {}
            Expr::Binary {
                op: BinOp::And | BinOp::Or,
                lhs,
                rhs,
                ..
            } => {
                self.assume(lhs, holds);
                self.assume(rhs, holds);
            }
            Expr::Binary { op, ty, lhs, rhs } => self.compare(*op, *ty, lhs, rhs, holds),
            Expr::Unary {
                op: UnOp::Not,
                operand,
                ..
            } => self.assume(operand, !holds),
            Expr::Var(x) => {
                if let Some(&test) = self.tests.get(x) {
                    self.assume(test, holds);
                }
            }
            _ => {}
        }
    }

    fn compare(&mut self, op: BinOp, ty: OpTy, lhs: &Expr, rhs: &Expr, holds: bool) {
        if ty != OpTy::Int {
            return;
        }
        let equal = match op {
            BinOp::Eq => holds,
            BinOp::Ne => !holds,
            _ => false,
        };
        if equal {
            if let (Some(a), Some(b)) = (self.term(lhs), self.term(rhs)) {
                self.terms.join(a, b);
            }
            return;
        }
        // The order the comparison being `holds` says between its operands: `a < b` is strict
        // in one direction, `a <= b` in the other, and the negations exchange the directions.
        // `Eq` and `Ne` that do not say the values are equal say no order.
        let (lhs_first, strict) = match (op, holds) {
            (BinOp::Lt, true) | (BinOp::Ge, false) => (true, true),
            (BinOp::Le, true) | (BinOp::Gt, false) => (true, false),
            (BinOp::Gt, true) | (BinOp::Le, false) => (false, true),
            (BinOp::Ge, true) | (BinOp::Lt, false) => (false, false),
            _ => return,
        };
        let (Some(a), Some(b)) = (self.term(lhs), self.term(rhs)) else {
            return;
        };
        if lhs_first {
            self.terms.le(a, b, strict);
        } else {
            self.terms.le(b, a, strict);
        }
    }

    /// Binds the variables of a pattern that matched `value`. The fields of a constructor are the
    /// terms a field read gives.
    fn pattern(&mut self, p: &Pat, value: Option<Term>) {
        match p {
            Pat::Bind(x) => self.bind(*x, value),
            Pat::Ctor { ctor, fields } => {
                for (k, field) in fields.iter().enumerate() {
                    let term = value.map(|v| self.terms.field(v, *ctor, k));
                    self.pattern(field, term);
                }
            }
            Pat::Tuple(parts) => {
                for part in parts {
                    self.pattern(part, None);
                }
            }
            Pat::List { elems, rest } => {
                for part in elems.iter().chain(rest.as_deref()) {
                    self.pattern(part, None);
                }
            }
            Pat::Wild | Pat::Lit(_) => {}
        }
    }

    /// The term of an expression that only reads: a variable, a literal, a field or a size. The
    /// walk has been through `e`, so the `let`s in front of it are bound.
    fn term(&mut self, mut e: &Expr) -> Option<Term> {
        while let Expr::Let { body, .. } = e {
            e = body;
        }
        match e {
            Expr::Var(x) => Some(self.value(*x)),
            Expr::Lit(Lit::Int(n)) => Some(self.terms.int(*n)),
            Expr::Field { base, ctor, index } => {
                let base = self.term(base)?;
                Some(self.terms.field(base, *ctor, *index))
            }
            Expr::Builtin {
                op: Builtin::ArraySize,
                args,
                ..
            } => {
                let array = self.term(args.first()?)?;
                Some(self.terms.size(array))
            }
            _ => None,
        }
    }
}

/// The `Recur` sites of the loop whose body is `body`, with their arguments. A nested loop
/// has its own sites, so only its inits are walked: they are evaluated outside it, and a
/// `Recur` there continues this loop. False when a `Recur` sits under a lambda, where it would
/// update a variable of this loop from a call the walk cannot see.
fn recur_sites<'a>(body: &'a Expr, sites: &mut Vec<&'a [Expr]>) -> bool {
    fn walk<'a>(e: &'a Expr, under_lambda: bool, sites: &mut Vec<&'a [Expr]>) -> bool {
        match e {
            Expr::Recur(args) => {
                if under_lambda {
                    return false;
                }
                sites.push(args);
                true
            }
            Expr::Lambda { body, .. } => walk(body, true, sites),
            Expr::Loop { inits, .. } => inits.iter().all(|init| walk(init, under_lambda, sites)),
            _ => {
                let mut ok = true;
                e.for_each_child(&mut |c| ok &= walk(c, under_lambda, sites));
                ok
            }
        }
    }
    walk(body, false, sites)
}

/// The comparison that holds when `op` does not.
fn negate(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Ge,
        BinOp::Le => BinOp::Gt,
        BinOp::Gt => BinOp::Le,
        BinOp::Ge => BinOp::Lt,
        BinOp::Eq => BinOp::Ne,
        BinOp::Ne => BinOp::Eq,
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::And | BinOp::Or => {
            op
        }
    }
}

/// `op` with its operands exchanged.
fn swap(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Gt,
        BinOp::Le => BinOp::Ge,
        BinOp::Gt => BinOp::Lt,
        BinOp::Ge => BinOp::Le,
        BinOp::Eq
        | BinOp::Ne
        | BinOp::Add
        | BinOp::Sub
        | BinOp::Mul
        | BinOp::Div
        | BinOp::Rem
        | BinOp::And
        | BinOp::Or => op,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::ir::Assert;
    use crate::opt::testing::{Arrays, add, eq, ne, panic, require};

    /// Two arrays, a flag and a loop that counts up to `Array.size(x)` and reads `y`.
    struct Two {
        a: Arrays,
        x: Local,
        y: Local,
        flag: Local,
        i: Local,
    }

    impl Two {
        fn new() -> Self {
            let mut a = Arrays::new();
            let (x, y, i) = (a.array("x"), a.array("y"), a.int("i"));
            let flag = a.m.local("flag", TypeId::BOOL);
            Two { a, x, y, flag, i }
        }

        fn same(&self) -> Expr {
            eq(self.a.size(var(self.x)), self.a.size(var(self.y)))
        }

        fn differ(&self) -> Expr {
            ne(self.a.size(var(self.x)), self.a.size(var(self.y)))
        }

        /// `Array.size(x) <= Array.size(y)`.
        fn le(&self) -> Expr {
            bin(
                BinOp::Le,
                OpTy::Int,
                self.a.size(var(self.x)),
                self.a.size(var(self.y)),
            )
        }

        /// `Array.size(y) <= Array.size(x)`: the wrong direction for a loop up to `size(x)`.
        fn le_swapped(&self) -> Expr {
            bin(
                BinOp::Le,
                OpTy::Int,
                self.a.size(var(self.y)),
                self.a.size(var(self.x)),
            )
        }

        /// The loop.
        fn read(&mut self) -> Expr {
            let body = self.a.load(self.y, self.i);
            let hi = self.a.size(var(self.x));
            self.a.map_range(int(0), hi, self.i, body)
        }

        /// The facts of `body` as the body of a function of `x`, `y` and `flag` that returns `ret`.
        fn facts(mut self, ret: TypeId, body: Expr) -> SizeFacts {
            let f = self
                .a
                .define("f", vec![self.x, self.y, self.flag], ret, body);
            if let Err(errors) = crate::ir::verify(&self.a.m) {
                panic!("{errors:?}");
            }
            of_body(&self.a.m, &self.a.m.functions[f].body)
        }

        /// Whether `y` is known to be as long as the loop after `check`, a value of type `()`.
        fn known_after(mut self, check: Expr) -> bool {
            let ret = self.a.floats();
            let read = self.read();
            let body = self.a.then(check, read);
            let (y, i) = (self.y, self.i);
            self.facts(ret, body).in_range(y, i)
        }
    }

    /// Every way to write the check makes the sizes equal after it.
    #[test]
    fn a_check_that_panics_otherwise_makes_the_sizes_equal() {
        type Check = fn(&mut Two) -> Expr;
        let checks: &[(&str, Check)] = &[
            ("==", |t| require(t.same())),
            ("!=", |t| if_(t.differ(), panic("no"), unit())),
            ("not", |t| {
                if_(unary(UnOp::Not, OpTy::Bool, t.same()), panic("no"), unit())
            }),
            ("and", |t| {
                require(bin(BinOp::And, OpTy::Bool, var(t.flag), t.same()))
            }),
            ("or", |t| {
                if_(
                    bin(BinOp::Or, OpTy::Bool, var(t.flag), t.differ()),
                    panic("no"),
                    unit(),
                )
            }),
            ("nested", |t| {
                if_(var(t.flag), require(t.same()), panic("no"))
            }),
            ("bound to a variable", |t| {
                let ok = t.a.m.local("ok", TypeId::BOOL);
                let_(ok, t.same(), require(var(ok)))
            }),
            ("the panic before the end of the branch", |t| {
                let never = t.a.m.local("_", TypeId::UNIT);
                if_(t.same(), unit(), let_(never, panic("no"), unit()))
            }),
        ];
        for (name, check) in checks {
            let mut t = Two::new();
            let check = check(&mut t);
            assert!(t.known_after(check), "{name}");
        }
    }

    /// A check that lets the program go on when the sizes differ says nothing.
    #[test]
    fn a_check_that_returns_says_nothing() {
        type Check = fn(&mut Two) -> Expr;
        let checks: &[(&str, Check)] = &[
            ("none", |_| unit()),
            ("both branches return", |t| if_(t.same(), unit(), unit())),
            ("the sizes differ", |t| require(t.differ())),
            ("only one side of or", |t| {
                require(bin(BinOp::Or, OpTy::Bool, var(t.flag), t.same()))
            }),
            ("only in one branch", |t| {
                if_(var(t.flag), require(t.same()), unit())
            }),
            ("the size of one of them is a number", |t| {
                require(eq(t.a.size(var(t.y)), int(3)))
            }),
        ];
        for (name, check) in checks {
            let mut t = Two::new();
            let check = check(&mut t);
            assert!(!t.known_after(check), "{name}");
        }
    }

    /// An order check before the loop also counts: the counter is below the loop end, and the
    /// end is at most the size read, so it is below that size in every iteration.
    #[test]
    fn a_size_order_check_makes_the_loop_read_in_range() {
        let t = Two::new();
        let check = require(t.le());
        assert!(t.known_after(check), "size(x) <= size(y)");

        let t = Two::new();
        let check = require(t.le_swapped());
        assert!(
            !t.known_after(check),
            "size(y) <= size(x) says nothing about a loop up to size(x) reading y"
        );
    }

    /// `assert Array.size(x) == Array.size(y)` is a check.
    #[test]
    fn an_assert_is_a_check() {
        let t = Two::new();
        let check = Expr::Assert(Box::new(Assert {
            cond: AssertCond::Compare {
                op: BinOp::Eq,
                op_ty: OpTy::Int,
                ty: TypeId::INT,
                lhs: t.a.size(var(t.x)),
                rhs: t.a.size(var(t.y)),
            },
            text: String::new(),
            location: None,
        }));
        assert!(t.known_after(check));
    }

    /// A branch knows its own test, and the other one does not.
    #[test]
    fn a_fact_of_a_branch_stays_in_it() {
        let mut t = Two::new();
        let ret = t.a.floats();
        let (first, second) = (t.i, t.a.int("i"));
        let in_then = t.read();
        t.i = second;
        let in_else = t.read();
        let body = if_(t.same(), in_then, in_else);
        let y = t.y;
        let facts = t.facts(ret, body);
        assert!(facts.in_range(y, first));
        assert!(!facts.in_range(y, second));
    }

    /// What an `escape` guards may stop before the check: neither its arms nor what follows know it.
    #[test]
    fn a_check_an_escape_guards_is_not_known_after_it() {
        let t = Two::new();
        let check = escape(require(t.same()), vec![arm(Pat::Wild, unit())]);
        assert!(!t.known_after(check));
    }

    /// A test inside the loop does not count: the answer holds at the start of the iteration.
    #[test]
    fn a_test_inside_the_loop_does_not_count() {
        let mut t = Two::new();
        let ret = t.a.floats();
        let element = if_(t.same(), t.a.load(t.y, t.i), float(0.0));
        let hi = t.a.size(var(t.x));
        let body = t.a.map_range(int(0), hi, t.i, element);
        let (y, i) = (t.y, t.i);
        assert!(!t.facts(ret, body).in_range(y, i));
    }

    /// Two reads of the same field are one array, a pattern reads the field too, and the fields of
    /// two records are two arrays.
    #[test]
    fn a_field_is_one_value_wherever_it_is_read() {
        let mut a = Arrays::new();
        let (u, v) = (a.record("u"), a.record("v"));
        let (xs, ys, zs, i) = (a.array("xs"), a.array("ys"), a.array("zs"), a.int("i"));
        let sum = bin(
            BinOp::Add,
            OpTy::Float,
            a.load(ys, i),
            bin(BinOp::Add, OpTy::Float, a.load(xs, i), a.load(zs, i)),
        );
        let element = let_(ys, a.values(u), sum);
        let hi = a.size(a.values(u));
        let made = a.map_range(int(0), hi, i, element);
        let body = match_(
            var(u),
            vec![arm(
                p_ctor(a.vector, vec![Pat::Bind(xs)]),
                let_(zs, a.values(v), made),
            )],
        );
        let ret = a.floats();
        let f = a.define("f", vec![u, v], ret, body);
        let facts = of_body(&a.m, &a.m.functions[f].body);
        assert!(facts.in_range(ys, i), "the field read again in the loop");
        assert!(facts.in_range(xs, i), "the field a pattern bound");
        assert!(!facts.in_range(zs, i), "the field of another record");
    }

    /// The facts about `let b = ArrayMapRange(lo, hi, |j| 0.0)` and a loop `from..to` that reads it.
    fn made(
        lo: Expr,
        hi: impl Fn(&Arrays, Local) -> Expr,
        from: Expr,
        to: impl Fn(&Arrays, Local, Local) -> Expr,
    ) -> (bool, bool) {
        let mut a = Arrays::new();
        let (b, n, i, j) = (a.array("b"), a.int("n"), a.int("i"), a.int("j"));
        let (hi, to) = (hi(&a, n), to(&a, b, n));
        let producer = a.map_range(lo, hi, j, float(0.0));
        let read = a.load(b, i);
        let consumer = a.map_range(from, to, i, read);
        let ret = a.floats();
        let f = a.define("f", vec![n], ret, let_(b, producer, consumer));
        let facts = of_body(&a.m, &a.m.functions[f].body);
        (facts.is_exact(b), facts.in_range(b, i))
    }

    /// `ArrayMapRange(0, n, f)` has n elements when n is not negative, and max(0, n) otherwise.
    #[test]
    fn the_size_of_a_mapped_range() {
        let size = |a: &Arrays, b: Local, _: Local| a.size(var(b));
        let four = |_: &Arrays, _: Local| int(4);
        assert_eq!(made(int(0), four, int(0), size), (true, true));
        assert_eq!(made(int(0), four, int(0), |_, _, _| int(4)), (true, true));
        assert_eq!(made(int(0), four, int(0), |_, _, _| int(5)), (true, false));
        // The sign of n is not known: only the size of the array itself is a bound for it.
        let n = |_: &Arrays, n: Local| var(n);
        assert_eq!(made(int(0), n, int(0), size), (false, true));
        assert_eq!(made(int(0), n, int(0), |_, _, n| var(n)), (false, false));
        assert_eq!(made(int(0), |_, _| int(-1), int(0), size), (false, true));
        // Position p of a range that starts at 1 holds f(p + 1).
        assert_eq!(made(int(1), four, int(0), size), (false, true));
        // The counter may start above 0, not below it.
        assert_eq!(made(int(0), four, int(1), size), (true, true));
        assert_eq!(made(int(0), four, int(-1), size), (true, false));
    }

    /// `Array.set` keeps the size.
    #[test]
    fn a_written_array_has_the_same_size() {
        let mut a = Arrays::new();
        let (x, y, i) = (a.array("x"), a.array("y"), a.int("i"));
        let written = a.set(var(x), int(0), float(1.0));
        let read = a.load(y, i);
        let hi = a.size(var(x));
        let body = let_(y, written, a.map_range(int(0), hi, i, read));
        let ret = a.floats();
        let f = a.define("f", vec![x], ret, body);
        assert!(of_body(&a.m, &a.m.functions[f].body).in_range(y, i));
    }

    /// A loop variable starts as its init and changes, so it is not the init's value.
    #[test]
    fn a_loop_variable_is_not_its_init() {
        let mut t = Two::new();
        let ret = t.a.floats();
        let v = t.a.array("v");
        let hi = t.a.size(var(t.x));
        let element = t.a.load(v, t.i);
        let body = Expr::Loop {
            vars: vec![v],
            inits: vec![var(t.x)],
            body: Box::new(t.a.map_range(int(0), hi, t.i, element)),
        };
        let i = t.i;
        assert!(!t.facts(ret, body).in_range(v, i));
    }

    /// The counter of an outer loop is asked about in an inner one and answered for its own loop.
    #[test]
    fn the_counter_of_an_outer_loop() {
        let mut t = Two::new();
        let ret = t.a.floats();
        let (j, row) = (t.a.int("j"), t.a.array("row"));
        let inner = t.a.load(t.x, t.i);
        let inner = t.a.map_range(int(0), int(2), j, inner);
        let hi = t.a.size(var(t.x));
        let element = let_(row, inner, float(0.0));
        let body = t.a.map_range(int(0), hi, t.i, element);
        let (x, i) = (t.x, t.i);
        let facts = t.facts(ret, body);
        assert!(facts.in_range(x, i));
        assert!(!facts.in_range(x, j));
    }

    /// An order fact is transitive, keeps whether any step was strict, and can be undone.
    #[test]
    fn an_order_is_transitive_and_can_be_undone() {
        let mut terms = Terms::default();
        let (a, b, c) = (terms.fresh(false), terms.fresh(false), terms.fresh(false));
        terms.le(a, b, false);
        terms.le(b, c, true);
        assert!(terms.prove_le(a, c));
        assert!(
            terms.prove_lt(a, c),
            "one strict step makes the path strict"
        );
        assert!(!terms.prove_lt(c, a));
        assert!(!terms.prove_le(c, a));
        assert!(terms.prove_le(a, a));
        assert!(!terms.prove_lt(a, a));

        let mark = terms.mark();
        let d = terms.fresh(false);
        terms.le(c, d, false);
        assert!(terms.prove_lt(a, d));
        terms.undo(mark);
        assert!(!terms.prove_le(a, d), "the undone step is gone");
        assert!(terms.prove_lt(a, c), "an earlier order survives the undo");
    }

    /// A loop over an array in one function: `loop(i = init, acc = 0.0) { if i < size(x) {
    /// recur(step, acc + x[i] + y[i]) } else { acc } }`, the reads as the fused test and load.
    /// With `flipped` the branches exchange, so the test is `size(x) <= i`.
    #[allow(clippy::too_many_arguments)]
    fn dot_body(
        a: &mut Arrays,
        x: Local,
        y: Local,
        i: Local,
        acc: Local,
        init: Expr,
        step: Expr,
        flipped: bool,
    ) -> Expr {
        let element = add(a.get(x, i), a.get(y, i));
        let next = add(var(acc), element);
        let guard = if flipped {
            bin(BinOp::Ge, OpTy::Int, var(i), a.size(var(x)))
        } else {
            bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(x)))
        };
        let recur = Expr::Recur(vec![step, next]);
        let body = if flipped {
            if_(guard, var(acc), recur)
        } else {
            if_(guard, recur, var(acc))
        };
        Expr::Loop {
            vars: vec![i, acc],
            inits: vec![init, float(0.0)],
            body: Box::new(body),
        }
    }

    /// The facts of `body` as a function of `params`.
    fn loop_facts(a: &mut Arrays, params: Vec<Local>, body: Expr) -> SizeFacts {
        let ret = TypeId::FLOAT;
        let f = a.define("f", params, ret, body);
        if let Err(errors) = crate::ir::verify(&a.m) {
            panic!("{errors:?}");
        }
        of_body(&a.m, &a.m.functions[f].body)
    }

    /// The counter of a loop that starts at 0 and counts up to a size is in range in its
    /// continuing branch, for that array and for a second one the program checked to be at
    /// least as long. Every way of writing the guard says the same.
    #[test]
    fn a_loop_counter_at_zero_is_in_range_under_its_guard() {
        for flipped in [false, true] {
            let mut a = Arrays::new();
            let (x, y, i, acc) = (a.array("x"), a.array("y"), a.int("i"), a.number("acc"));
            let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
            let body = dot_body(&mut a, x, y, i, acc, int(0), step, flipped);
            let body = a.then(
                require(bin(BinOp::Le, OpTy::Int, a.size(var(x)), a.size(var(y)))),
                body,
            );
            let facts = loop_facts(&mut a, vec![x, y], body);
            assert!(facts.in_range(x, i), "flipped={flipped}");
            assert!(facts.in_range(y, i), "flipped={flipped}");
        }

        let mut a = Arrays::new();
        let (x, y, i, acc) = (a.array("x"), a.array("y"), a.int("i"), a.number("acc"));
        let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let body = dot_body(&mut a, x, y, i, acc, int(0), step, false);
        let facts = loop_facts(&mut a, vec![x, y], body);
        assert!(facts.in_range(x, i), "the guarded array");
        assert!(!facts.in_range(y, i), "no check relates the sizes");
    }

    /// A counter whose start is not known to be at least 0, or whose step is not 1, is not a
    /// counter the analysis can count: the test stays.
    #[test]
    fn a_loop_counter_with_an_unknown_start_or_step_is_not_proved() {
        let mut a = Arrays::new();
        let (x, y, i, acc, n) = (
            a.array("x"),
            a.array("y"),
            a.int("i"),
            a.number("acc"),
            a.int("n"),
        );
        let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let body = dot_body(&mut a, x, y, i, acc, var(n), step, false);
        let facts = loop_facts(&mut a, vec![x, y, n], body);
        assert!(!facts.in_range(x, i), "the start is a parameter");
        assert!(!facts.in_range(y, i));

        let mut a = Arrays::new();
        let (x, y, i, acc) = (a.array("x"), a.array("y"), a.int("i"), a.number("acc"));
        let step = bin(BinOp::Add, OpTy::Int, var(i), int(2));
        let body = dot_body(&mut a, x, y, i, acc, int(0), step, false);
        let facts = loop_facts(&mut a, vec![x, y], body);
        assert!(!facts.in_range(x, i), "the step is 2, not 1");
    }

    /// A read in the branch that leaves the loop is at the counter value that failed the
    /// guard, so the guard proves nothing there.
    #[test]
    fn a_read_in_the_exit_branch_is_not_proved() {
        let mut a = Arrays::new();
        let (x, i, acc) = (a.array("x"), a.int("i"), a.number("acc"));
        let guard = bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(x)));
        let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let body = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(guard, Expr::Recur(vec![step, var(acc)]), a.get(x, i))),
        };
        let facts = loop_facts(&mut a, vec![x], body);
        assert!(!facts.in_range(x, i));
    }

    /// The bound of the guard is a variable let-bound in the loop body to another loop variable
    /// that moves (`n` counts down from the size of `x`): the bound expression itself reads no
    /// loop variable, but the bound does not stand still, and no order relates it to the size
    /// read in any turn. The counter is not proved, so the test stays.
    #[test]
    fn a_counter_bounded_by_a_let_bound_loop_variable_is_not_proved() {
        let mut a = Arrays::new();
        let (x, i, acc, n, b, u) = (
            a.array("x"),
            a.int("i"),
            a.number("acc"),
            a.int("n"),
            a.int("b"),
            a.number("u"),
        );
        let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let down = bin(BinOp::Sub, OpTy::Int, var(n), int(1));
        let guard = bin(BinOp::Lt, OpTy::Int, var(i), var(b));
        let then = let_(
            u,
            a.get(x, i),
            Expr::Recur(vec![step, add(var(acc), var(u)), down]),
        );
        let body = Expr::Loop {
            vars: vec![i, acc, n],
            inits: vec![int(0), float(0.0), a.size(var(x))],
            body: Box::new(let_(b, var(n), if_(guard, then, var(acc)))),
        };
        let facts = loop_facts(&mut a, vec![x], body);
        assert!(
            !facts.in_range(x, i),
            "the bound is let-bound to a loop variable that moves"
        );
    }

    /// A default-giving read in the branch that leaves the loop is at the counter value that
    /// failed the guard, so the guard proves nothing there: the read blocks the pair even
    /// though the read in the continuing branch is proved. The control, with the exit branch
    /// reading no element, is decided.
    #[test]
    fn a_get_or_in_the_exit_branch_blocks_the_loop_counter_pair() {
        for blocked in [true, false] {
            let mut a = Arrays::new();
            let (x, y, i, acc, u) = (
                a.array("x"),
                a.array("y"),
                a.int("i"),
                a.number("acc"),
                a.number("u"),
            );
            let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
            let then = let_(
                u,
                add(a.get(x, i), a.get(y, i)),
                Expr::Recur(vec![step, add(var(acc), var(u))]),
            );
            let guard = bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(x)));
            let exit = if blocked {
                builtin_ty(
                    Builtin::ArrayGetOr,
                    vec![TypeId::FLOAT],
                    vec![var(x), var(i), float(0.0)],
                )
            } else {
                var(acc)
            };
            let body = Expr::Loop {
                vars: vec![i, acc],
                inits: vec![int(0), float(0.0)],
                body: Box::new(if_(guard, then, exit)),
            };
            let body = a.then(
                require(bin(BinOp::Le, OpTy::Int, a.size(var(x)), a.size(var(y)))),
                body,
            );
            let facts = loop_facts(&mut a, vec![x, y], body);
            assert_eq!(
                facts.in_range(x, i),
                !blocked,
                "the exit-branch read blocks the pair for x"
            );
            assert!(
                facts.in_range(y, i),
                "the exit branch reads no element of y, so its pair is decided"
            );
        }
    }

    /// A lambda made in the continuing branch captures the counter by value, so the guard the
    /// branch stands under bounds the captured value too: a read of the guarded (and of the
    /// checked) array inside the lambda is proved, and with no other read at the pair the pair
    /// is decided.
    #[test]
    fn a_lambda_in_the_continuing_branch_capturing_the_counter_is_proved() {
        let mut a = Arrays::new();
        let (x, y, i, acc) = (a.array("x"), a.array("y"), a.int("i"), a.number("acc"));
        let fn_ty = a.m.fn_type(vec![], TypeId::FLOAT);
        let f = a.m.local("f", fn_ty);
        let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let element = add(a.get(x, i), a.get(y, i));
        let then = let_(
            f,
            lambda(vec![], fn_ty, element),
            Expr::Recur(vec![step, var(acc)]),
        );
        let guard = bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(x)));
        let body = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(guard, then, var(acc))),
        };
        let body = a.then(
            require(bin(BinOp::Le, OpTy::Int, a.size(var(x)), a.size(var(y)))),
            body,
        );
        let facts = loop_facts(&mut a, vec![x, y], body);
        assert!(
            facts.in_range(x, i),
            "the in-lambda read of the guarded array"
        );
        assert!(
            facts.in_range(y, i),
            "the in-lambda read of the checked array"
        );
    }

    /// A lambda made before the loop guard captures the counter by value as the value of that
    /// turn, which the guard has not bounded: the exit turn's captured value can be at the
    /// bound. Its in-lambda read of `y` is not proved, so it blocks the pair for `y` even
    /// though the reads in the continuing branch are proved (the pair for `x`, which the
    /// lambda does not read, is decided).
    #[test]
    fn a_lambda_before_the_loop_guard_capturing_the_counter_is_not_proved() {
        let mut a = Arrays::new();
        let (x, y, i, acc, u) = (
            a.array("x"),
            a.array("y"),
            a.int("i"),
            a.number("acc"),
            a.number("u"),
        );
        let fn_ty = a.m.fn_type(vec![], TypeId::FLOAT);
        let f = a.m.local("f", fn_ty);
        let step = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let captured = lambda(vec![], fn_ty, a.get(y, i));
        let element = add(a.get(x, i), a.get(y, i));
        let then = let_(u, element, Expr::Recur(vec![step, add(var(acc), var(u))]));
        let guard = bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(x)));
        let body = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(let_(f, captured, if_(guard, then, var(acc)))),
        };
        let body = a.then(
            require(bin(BinOp::Le, OpTy::Int, a.size(var(x)), a.size(var(y)))),
            body,
        );
        let facts = loop_facts(&mut a, vec![x, y], body);
        assert!(
            facts.in_range(x, i),
            "the continuing branch reads x under the guard"
        );
        assert!(
            !facts.in_range(y, i),
            "the lambda made before the guard is not bounded by it"
        );
    }

    /// Two counters moving towards each other, each the bound of the other: neither bound is
    /// a value that stands still while the loop runs, so neither counter is proved. This is
    /// the shape of reversing an array between two positions.
    #[test]
    fn a_counter_bounded_by_another_counter_is_not_proved() {
        let mut a = Arrays::new();
        let (x, lo, hi, n) = (a.array("x"), a.int("lo"), a.int("hi"), a.int("n"));
        let u = a.number("u");
        let step_lo = bin(BinOp::Add, OpTy::Int, var(lo), int(1));
        let step_hi = bin(BinOp::Sub, OpTy::Int, var(hi), int(1));
        let guard = bin(BinOp::Lt, OpTy::Int, var(lo), var(hi));
        let body = Expr::Loop {
            vars: vec![lo, hi],
            inits: vec![int(0), var(n)],
            body: Box::new(if_(
                guard,
                let_(
                    u,
                    add(a.get(x, lo), a.get(x, hi)),
                    Expr::Recur(vec![step_lo, step_hi]),
                ),
                unit(),
            )),
        };
        let f = a.define("f", vec![x, n], TypeId::UNIT, body);
        if let Err(errors) = crate::ir::verify(&a.m) {
            panic!("{errors:?}");
        }
        let facts = of_body(&a.m, &a.m.functions[f].body);
        assert!(
            !facts.in_range(x, lo),
            "the bound moves: it is the other counter"
        );
        assert!(
            !facts.in_range(x, hi),
            "the bound moves, and the step is -1"
        );
    }

    /// Undoing a join takes the mark and the class back, and leaves an earlier join alone.
    #[test]
    fn a_join_can_be_undone() {
        let mut terms = Terms::default();
        let (a, b, n) = (terms.fresh(false), terms.fresh(false), terms.int(3));
        terms.join(a, b);
        assert!(!terms.is_natural(a));
        let mark = terms.mark();
        terms.join(b, n);
        assert!(terms.prove_le(a, n) && terms.prove_le(n, a), "one class");
        assert!(terms.is_natural(a));
        terms.undo(mark);
        assert!(terms.prove_le(a, b) && terms.prove_le(b, a), "one class");
        assert!(!terms.prove_le(a, n), "the join is undone");
        assert!(!terms.is_natural(a));
        assert!(terms.is_natural(n));
    }

    /// A counted `Expr::Loop` records its in-range proof only for its step branch, not globally
    /// (since `i >= hi` in the exit branch).
    #[test]
    fn counted_loop_fact_is_scoped_to_step_branch() {
        let mut a = Arrays::new();
        let (xs, i, acc) = (a.array("xs"), a.int("i"), a.m.local("acc", TypeId::FLOAT));
        let step_i = bin(BinOp::Add, OpTy::Int, var(i), int(1));
        let cond = bin(BinOp::Lt, OpTy::Int, var(i), a.size(var(xs)));
        let get_step = builtin_ty(
            Builtin::ArrayGetOr,
            vec![TypeId::FLOAT],
            vec![var(xs), var(i), float(0.0)],
        );
        let get_exit = builtin_ty(
            Builtin::ArrayGetOr,
            vec![TypeId::FLOAT],
            vec![var(xs), var(i), float(99.0)],
        );
        let loop_expr = Expr::Loop {
            vars: vec![i, acc],
            inits: vec![int(0), float(0.0)],
            body: Box::new(if_(
                cond,
                Expr::Recur(vec![
                    step_i,
                    bin(BinOp::Add, OpTy::Float, var(acc), get_step),
                ]),
                get_exit,
            )),
        };
        let f = a.define("f", vec![xs], TypeId::FLOAT, loop_expr);
        let facts = of_body(&a.m, &a.m.functions[f].body);
        assert!(
            !facts.in_range(xs, i),
            "counted loop counter must not be globally in-range"
        );
        assert!(
            facts.in_step_range(xs, i),
            "counted loop counter should be in-range within the step branch"
        );
    }
}
