//! One loop for a chain of elementwise operations on arrays.
//!
//! A library that works on arrays builds a new array for each operation. `a.add(b.scale(k)).sub(c)`
//! of vectors is three loops, two arrays that live only until the next loop has read them, and a
//! record around each. This group of passes makes it one loop that computes the whole expression
//! for one position.
//!
//! The law that does it, [`array_compose`](super::fusion::LawId::ArrayCompose), needs to see a loop
//! that reads the array of another loop, and four things of a library stand between the two. The
//! other passes of the group remove them:
//!
//! | Pass | Counter | What it removes |
//! |---|---|---|
//! | [`reduce::flatten`] | [`Stats::flatten`] | bindings inside the value of a `let`, and constructors and their arguments without a name |
//! | [`reduce::project`] | [`Stats::project`] | the record around the array |
//! | [`reduce::copy`] | [`Stats::copy`] | a second name of the array in the loop that reads it |
//! | [`reduce::dead`] | [`Stats::dead`] | bindings nothing reads: the record, and what only it read |
//! | [`reduce::in_range`] | [`Stats::in_range`] | the test of an index that counts a loop over an array of the same size |
//! | `fusion::compose` | [`Stats::array_compose`] | the loop and the array |
//!
//! They run in this order. The analysis [`sizes`] runs before `in_range` and serves the law too:
//! `in_range` binds nothing, so the facts stay true. `dead` runs again at the end, because the law
//! leaves the size of an array it removed.
//!
//! # Where it runs
//!
//! After monomorphisation, once per build ([`super::after_monomorphization`]). Before that a
//! generic operation has a type parameter as its element: `x.add(y)` is a call of a trait function
//! that may do anything, and a read of an element that may have no representation is still a `match`
//! on `Array.get`. δ runs just before this group and copies the operations into their caller; the
//! compile-time evaluation runs after it and sees the composed loops.
//!
//! The passes rely on a property of a monomorphic module: every local is bound once in it
//! (`crate::mono` makes a new local for each binder it copies, and δ for each binder of a body it
//! copies). So a name can be moved to a larger scope without a clash. Each pass keeps that.
//!
//! # Rounds
//!
//! The group works on one function body at a time. It repeats the sequence until a round changes
//! nothing, at most [`MAX_ROUNDS`] times. One round composes a chain of any length and the next one
//! names and propagates what the law left; the cap is a guard, not a limit a program meets.
//!
//! A body is only touched when something is gained. The first four passes only prepare it, so if a
//! round of them ends with no test removed and no loop composed, the body is put back as it was,
//! and the counters show nothing. A body with no loop over an array, or with one loop and no index
//! test in it, is not looked at.
//!
//! # Not done
//!
//! - **A loop with an accumulator as the reader.** `Array.fold` and a dot product are an
//!   [`Expr::Loop`], and a temporary they read stays. The law would need the bound of the loop's
//!   counter ([`sizes`] knows only counters of `ArrayMapRange`) and a place at the start of the
//!   iteration for the element.
//! - **A size check in a function that is still called.** `sizes` reads one body. A check δ did not
//!   copy, because the function is too large, says nothing.
//! - **A producer that may stop the program.** An element that divides by an Int, or that still
//!   tests an index, stays in its own loop: evaluated later, its defect could come after another
//!   one.
//! - **What the caller of a function does with its result.** An operation that returns its array to
//!   another function builds it.
//!
//! [`sizes`]: super::analysis::sizes

use rustc_hash::{FxHashMap, FxHashSet};

use crate::intrinsics::Builtin;
use crate::ir::{Callee, Expr, FnId, Lit, Module, Type, TypeId};

use super::analysis::effect::{self, EffectSummaries};
use super::analysis::sizes::{self, SizeFacts};
use super::reduce::subst::for_each_binder;
use super::{Options, RuleStats, Stats, fusion, reduce};

/// The most rounds over one body.
pub const MAX_ROUNDS: u32 = 8;

/// Runs the group on every function of a monomorphic module and returns what it changed.
pub(super) fn run(m: &mut Module, options: Options) -> Stats {
    let mut stats = Stats::default();
    let work: Vec<FnId> = m
        .functions
        .iter()
        .filter(|(_, function)| has_work(&function.body))
        .map(|(f, _)| f)
        .collect();
    if work.is_empty() {
        return stats;
    }
    let mut cx = Context::new(m);
    for f in work {
        let before = m.functions[f].body.clone();
        let mut body = std::mem::replace(&mut m.functions[f].body, Expr::Lit(Lit::Unit));
        let done = rounds(m, &mut cx, f, &mut body, options);
        if done.in_range + done.array_compose > 0 {
            stats.merge(done);
        } else {
            // A site that was declined is a decision about the program, whatever became of the
            // body.
            stats.deopt += done.deopt;
            body = before;
        }
        m.functions[f].body = body;
    }
    stats
}

/// Repeats the passes on one body until a round changes nothing.
fn rounds(m: &mut Module, cx: &mut Context, f: FnId, body: &mut Expr, options: Options) -> Stats {
    let rules = options.rules;
    let mut total = Stats::default();
    for _ in 0..MAX_ROUNDS {
        let mut round = Stats::default();
        if rules.flatten {
            let done = reduce::flatten(m, cx, body);
            round.flatten += done.applied;
            round.deopt += done.deopt;
            check(m, f, body);
        }
        if rules.project {
            let done = reduce::project(m, cx, body);
            round.project += done.applied;
            round.deopt += done.deopt;
            check(m, f, body);
        }
        if rules.copy {
            let done = reduce::copy(m, cx, body);
            round.copy += done.applied;
            round.deopt += done.deopt;
            check(m, f, body);
        }
        if rules.dead {
            round.dead += dead(m, cx, f, body).applied;
        }
        let facts = if rules.in_range || options.laws.array_compose {
            sizes::of_body(m, body)
        } else {
            SizeFacts::default()
        };
        if rules.in_range {
            let done = reduce::in_range(m, cx, &facts, body);
            round.in_range += done.applied;
            round.deopt += done.deopt;
            check(m, f, body);
        }
        if options.laws.array_compose {
            let done = fusion::array_compose(m, cx, &facts, body);
            round.array_compose += done.applied;
            round.deopt += done.deopt;
            check(m, f, body);
        }
        if rules.dead {
            let done = dead(m, cx, f, body);
            round.dead += done.applied;
            round.deopt += done.deopt;
        }
        // A site that is declined in one round may be taken in the next; the last round says which
        // ones stayed.
        total.deopt = std::mem::take(&mut round.deopt);
        let changed = !round.is_empty();
        total.merge(round);
        if !changed {
            break;
        }
    }
    total
}

fn dead(m: &Module, cx: &mut Context, f: FnId, body: &mut Expr) -> RuleStats {
    let done = reduce::dead(m, cx, body);
    check(m, f, body);
    done
}

/// Whether the group can gain anything in `body`: there are two loops over arrays, or one with an
/// index test.
fn has_work(body: &Expr) -> bool {
    fn count(e: &Expr, inside: bool, loops: &mut u32, tests: &mut u32) {
        let mut inside = inside;
        match e {
            Expr::Builtin {
                op: Builtin::ArrayMapRange,
                ..
            } => {
                *loops += 1;
                inside = true;
            }
            Expr::Builtin {
                op: Builtin::ArrayGetOr,
                ..
            } if inside => *tests += 1,
            Expr::If { cond, .. } if inside && super::r#loop::in_range(cond).is_some() => {
                *tests += 1;
            }
            _ => {}
        }
        e.for_each_child(&mut |c| count(c, inside, loops, tests));
    }
    let (mut loops, mut tests) = (0, 0);
    count(body, false, &mut loops, &mut tests);
    loops > 1 || tests > 0
}

/// Checks the types and the scopes of a body after a pass. A failure is a compiler bug.
fn check(m: &Module, f: FnId, body: &Expr) {
    #[cfg(debug_assertions)]
    if let Err(errors) = crate::ir::verify_body(m, f, body) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!(
            "a pass over the loops of arrays produced ill-formed IR (a compiler bug):\n{}",
            lines.join("\n")
        );
    }
    #[cfg(not(debug_assertions))]
    let _ = (m, f, body);
}

/// What the passes of the group ask about the module.
///
/// It is made once, before the first body is rewritten. The passes only remove what a function may
/// do, so an answer from before is still a safe one.
pub(in crate::opt) struct Context {
    effects: EffectSummaries,
    writers: FxHashSet<FnId>,
    finalizers: FxHashMap<TypeId, bool>,
}

impl Context {
    /// The context of a monomorphic module whose functions all have their bodies.
    pub fn new(m: &Module) -> Self {
        Context {
            effects: effect::of_module(m),
            writers: writers(m),
            finalizers: FxHashMap::default(),
        }
    }

    /// Whether evaluating `e` does nothing but make its value: no effect, failure, suspension or
    /// defect, and it ends.
    pub fn is_total(&self, m: &Module, e: &Expr) -> bool {
        effect::of_expr_in(m, e, &self.effects).is_pure()
    }

    /// Whether a call of `f` may write an array in place, in its own body or in one it calls.
    pub fn may_write(&self, f: FnId) -> bool {
        self.writers.contains(&f)
    }

    /// Whether a value of `ty` may hold something whose release a program can observe: a handler,
    /// an evidence table, a cell, a fiber scope, a value of the host, or a value whose type does
    /// not say what it holds (`Any`, and a function, which may have captured one of these).
    ///
    /// [`reduce::has_finalizer`] looks at the type itself only. This looks into the fields and
    /// elements too, because the passes of the group take records apart.
    pub fn holds_finalizer(&mut self, m: &Module, ty: TypeId) -> bool {
        *self
            .finalizers
            .entry(ty)
            .or_insert_with(|| may_hold_finalizer(m, ty))
    }

    /// Whether every variable that `e` reads or binds is of a type without a finalizer
    /// ([`Self::holds_finalizer`]). Then `e` may be moved or removed without a change of when one
    /// of them runs.
    pub fn reads_plain_data(&mut self, m: &Module, e: &Expr) -> bool {
        let mut plain = true;
        if let Expr::Var(x) = e {
            plain = !self.holds_finalizer(m, m.locals[*x].ty);
        }
        for_each_binder(e, &mut |x| {
            plain = plain && !self.holds_finalizer(m, m.locals[x].ty);
        });
        e.for_each_child(&mut |c| plain = plain && self.reads_plain_data(m, c));
        plain
    }
}

fn may_hold_finalizer(m: &Module, ty: TypeId) -> bool {
    let mut seen = FxHashSet::default();
    let mut open = vec![ty];
    while let Some(ty) = open.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match m.ty(ty) {
            Type::Int
            | Type::Int64
            | Type::UInt8
            | Type::UInt
            | Type::UInt64
            | Type::Float
            | Type::Bool
            | Type::String
            | Type::Bytes
            | Type::Unit
            | Type::Never
            | Type::Set(_) => {}
            // The module is monomorphic, so this is the parameter of an enum whose fields are
            // looked at. Its argument is looked at where the enum is applied.
            Type::Param(_) => {}
            Type::Array(element) | Type::List(element) => open.push(*element),
            Type::Tuple(elements) => open.extend(elements),
            Type::Enum(id, args) => {
                let def = &m.enums[*id];
                if def.external {
                    return true;
                }
                open.extend(args);
                open.extend(def.variants.iter().flat_map(|variant| &variant.tys));
            }
            Type::Fn(_)
            | Type::Handler(_)
            | Type::Evidence
            | Type::Cell(_)
            | Type::FiberScope
            | Type::Any => return true,
        }
    }
    false
}

/// Whether `e` itself may write an array in place, apart from what its children and the functions
/// it calls directly do.
///
/// `Array.set` writes into its array when nothing else refers to it. A call of a function value or
/// of a handler's operation, and a concurrency operation, run code that is not known here.
pub(in crate::opt) fn writes_itself(e: &Expr) -> bool {
    match e {
        Expr::Builtin {
            op: Builtin::ArraySet,
            ..
        }
        | Expr::Fiber { .. } => true,
        Expr::Builtin {
            op: Builtin::ArrayMapRange,
            args,
            ..
        } => !matches!(args.last(), Some(Expr::Lambda { .. })),
        Expr::Call { callee, .. } => !matches!(callee, Callee::Direct { .. }),
        _ => false,
    }
}

/// The functions that may write an array in place, in their own body or in one they call.
fn writers(m: &Module) -> FxHashSet<FnId> {
    fn scan(e: &Expr, writes: &mut bool, calls: &mut Vec<FnId>) {
        *writes |= writes_itself(e);
        if let Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } = e
        {
            calls.push(*f);
        }
        e.for_each_child(&mut |c| scan(c, writes, calls));
    }
    let mut callers: FxHashMap<FnId, Vec<FnId>> = FxHashMap::default();
    let mut found = Vec::new();
    for (f, function) in m.functions.iter() {
        let mut writes = function.external.is_some();
        let mut calls = Vec::new();
        scan(&function.body, &mut writes, &mut calls);
        for callee in calls {
            callers.entry(callee).or_default().push(f);
        }
        if writes {
            found.push(f);
        }
    }
    let mut writers = FxHashSet::default();
    while let Some(f) = found.pop() {
        if writers.insert(f) {
            found.extend(callers.get(&f).into_iter().flatten());
        }
    }
    writers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::ir::Local;
    use crate::opt::Rules;
    use crate::opt::fusion::Laws;
    use crate::opt::testing::{Arrays, add, eq, require};

    /// `a + b` of two vectors, as δ reduction leaves it: the check of the sizes, the names of the
    /// arrays, and the record.
    fn sum(a: &mut Arrays, x: Local, y: Local) -> Expr {
        let (xs, ys, i) = (a.array("xs"), a.array("ys"), a.int("i"));
        let element = add(a.get(xs, i), a.get(ys, i));
        let n = a.size(var(xs));
        let made = a.map_range(int(0), n, i, element);
        let rest = let_(xs, a.values(x), let_(ys, a.values(y), a.make(made)));
        let same = eq(a.size(a.values(x)), a.size(a.values(y)));
        a.then(require(same), rest)
    }

    /// The function `|u, v, w| (u + v) + w` in a new module.
    fn chain() -> (Arrays, FnId) {
        let mut a = Arrays::new();
        let (u, v, w, t) = (a.record("u"), a.record("v"), a.record("w"), a.record("t"));
        let first = sum(&mut a, u, v);
        let second = sum(&mut a, t, w);
        let ret = a.vector_type();
        let f = a.define("chain", vec![u, v, w], ret, let_(t, first, second));
        (a, f)
    }

    fn loops(e: &Expr) -> u32 {
        let mut count = u32::from(matches!(
            e,
            Expr::Builtin {
                op: Builtin::ArrayMapRange,
                ..
            }
        ));
        e.for_each_child(&mut |c| count += loops(c));
        count
    }

    /// The passes together make one loop of the chain and drop the record between, and a second
    /// run of the group changes nothing.
    #[test]
    fn a_chain_becomes_one_loop() {
        let (mut a, f) = chain();
        let stats = run(&mut a.m, Options::default());
        assert_eq!((stats.array_compose, stats.in_range), (1, 4), "{stats:?}");
        assert_eq!(loops(&a.m.functions[f].body), 1);
        crate::ir::verify(&a.m).expect("ill-formed IR");

        let once = a.m.functions[f].body.clone();
        let again = run(&mut a.m, Options::default());
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(a.m.functions[f].body, once);
    }

    /// Every pass is needed for the chain, and each has a flag. Without one of the first three the
    /// law finds no reader of the array; without the test removal the element may panic.
    #[test]
    fn each_pass_can_be_turned_off() {
        let all = Rules::default();
        let off = [
            (
                "flatten",
                Rules {
                    flatten: false,
                    ..all
                },
            ),
            (
                "project",
                Rules {
                    project: false,
                    ..all
                },
            ),
            ("copy", Rules { copy: false, ..all }),
            (
                "in_range",
                Rules {
                    in_range: false,
                    ..all
                },
            ),
        ];
        for (name, rules) in off {
            let (mut a, f) = chain();
            let options = Options {
                rules,
                ..Options::default()
            };
            let stats = run(&mut a.m, options);
            assert_eq!(stats.array_compose, 0, "without {name}: {stats:?}");
            assert_eq!(loops(&a.m.functions[f].body), 2, "without {name}");
        }

        let (mut a, f) = chain();
        let options = Options {
            laws: Laws::none(),
            ..Options::default()
        };
        let stats = run(&mut a.m, options);
        assert_eq!((stats.array_compose, stats.in_range), (0, 4), "{stats:?}");
        assert_eq!(loops(&a.m.functions[f].body), 2);
    }

    /// A body in which nothing is gained is put back as it was, with its names and records.
    #[test]
    fn a_body_that_gains_nothing_is_not_touched() {
        let mut a = Arrays::new();
        let (u, t, i, j) = (a.record("u"), a.record("t"), a.int("i"), a.int("j"));
        let first = a.map_range(int(0), int(3), i, float(0.0));
        let second = a.map_range(int(0), int(3), j, float(1.0));
        let (xs, ys) = (a.array("xs"), a.array("ys"));
        let body = let_(
            t,
            a.make(let_(xs, first, var(xs))),
            let_(ys, second, let_(u, var(t), a.values(u))),
        );
        let ret = a.floats();
        let f = a.define("f", vec![], ret, body.clone());
        let stats = run(&mut a.m, Options::default());
        assert!(stats.is_empty(), "{stats:?}");
        assert_eq!(a.m.functions[f].body, body);
    }
}
