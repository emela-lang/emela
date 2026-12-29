//! Sinking of an allocation into the one branch that reads it.
//!
//! ```text
//! let e = E(i); match o { Some(x) -> x; None -> fail e }   becomes
//! match o { Some(x) -> x; None -> { let e = E(i); fail e } }
//! ```
//!
//! # Contract
//!
//! ```text
//! Rule ID: sink
//! Theory: partial dead code elimination: a pure binding commutes with a branch that ignores it
//! Equation: let x = v; C[if c { a } else { b }] → C[if c { a } else { let x = v; b }]
//! Preconditions: `v` is a constructor, a tuple, a list or an interpolation that [`is_total`]
//!                accepts; C is a chain of `let`; of C, the condition and the branches, only one
//!                branch reads `x` (for a `match`, the scrutinee and the guards count as the
//!                condition); neither `v` nor a variable it reads may hold a finalizer.
//! Postconditions: `x` is bound at the start of the innermost such branch.
//! Preserves: evaluation order, effects, failures and suspension points, because `v` has none.
//!            Drop points of values with a finalizer.
//! Deopt: anything else stays where it is and is not counted.
//! Budget: none; the size of the program does not change.
//! Measures: [`crate::opt::Stats::sink`]; the error that a check gets as an argument, which δ
//!           binds in front of the test.
//! ```
//!
//! The value is only moved into a branch of the same evaluation, never into a lambda, a loop or a
//! `with`.

use rustc_hash::FxHashMap;

use crate::build::unit;
use crate::ir::{BinOp, Expr, Local, Module, OpTy, StrPart, has_builtin_show};
use crate::opt::reduce::may_hold_finalizer;
use crate::opt::{RuleStats, each_body};

/// Moves every allocation that one branch reads into that branch.
pub(in crate::opt) fn sink(m: &mut Module) -> RuleStats {
    let mut stats = RuleStats::default();
    each_body(m, &mut |m, body| {
        let mut sinker = Sinker::new(m);
        sinker.visit(body);
        if !sinker.moved.is_empty() {
            stats.applied += sinker.moved.values().map(|b| b.len() as u32).sum::<u32>();
            splice(body, &mut 0, &mut sinker.moved);
        }
    });
    stats
}

/// The bindings to put at the start of each branch, innermost first.
type Moved = FxHashMap<usize, Vec<(Local, Box<Expr>)>>;

/// A branch of a choice. Its id is its preorder index, so it contains the branches `id..=last`.
struct Branch {
    parent: usize,
    /// An ancestor further up, which makes a climb logarithmic in the depth.
    jump: usize,
    depth: usize,
    last: usize,
}

/// The reads of a binding that may move.
struct Reads {
    /// The index in [`Sinker::spine`] of the `let` chain that holds the binding.
    chain: usize,
    /// The first and the last branch that reads it.
    span: Option<(usize, usize)>,
}

/// Takes out the bindings that move. Each takes a climb of the branch tree, not a search for its
/// reads, so a body of n nodes takes O(n log n).
struct Sinker<'a> {
    m: &'a Module,
    /// The branches in preorder, after the function body itself.
    branches: Vec<Branch>,
    /// The current branch of every open `let` chain. An operand, a lambda or a loop starts a chain
    /// of its own, so a read in it counts for an outer binding where the outer chain stands.
    spine: Vec<usize>,
    reads: FxHashMap<Local, Reads>,
    moved: Moved,
}

impl<'a> Sinker<'a> {
    fn new(m: &'a Module) -> Self {
        let body = Branch {
            parent: 0,
            jump: 0,
            depth: 0,
            last: usize::MAX,
        };
        Sinker {
            m,
            branches: vec![body],
            spine: vec![0],
            reads: FxHashMap::default(),
            moved: Moved::default(),
        }
    }

    fn visit(&mut self, e: &mut Expr) {
        match e {
            Expr::Var(v) => {
                if let Some(reads) = self.reads.get_mut(v) {
                    let at = self.spine[reads.chain];
                    let (first, last) = reads.span.unwrap_or((at, at));
                    reads.span = Some((first.min(at), last.max(at)));
                }
            }
            Expr::Let { .. } => self.visit_let(e),
            _ => for_each_part(e, &mut |part, is_branch| {
                if is_branch {
                    self.visit_branch(part);
                } else {
                    self.visit_operand(part, self.here());
                }
            }),
        }
    }

    /// The body goes first: the reads in a value count where the value ends up.
    fn visit_let(&mut self, e: &mut Expr) {
        let Expr::Let { var, value, body } = e else {
            return;
        };
        if can_move(self.m, *var, value) {
            let chain = self.spine.len() - 1;
            self.reads.insert(*var, Reads { chain, span: None });
        }
        self.visit(body);
        let here = self.here();
        let span = self.reads.remove(var).and_then(|reads| reads.span);
        let to = span.map_or(here, |(first, last)| self.innermost(first, last));
        self.visit_operand(value, to);
        if to != here {
            let binding = (*var, std::mem::replace(value, Box::new(unit())));
            self.moved.entry(to).or_default().push(binding);
            *e = std::mem::replace(body, unit());
        }
    }

    /// Visits `e`, a chain of its own that is evaluated in the branch `at` of the current one.
    fn visit_operand(&mut self, e: &mut Expr, at: usize) {
        let here = self.enter(at);
        self.spine.push(at);
        self.visit(e);
        self.spine.pop();
        self.enter(here);
    }

    fn visit_branch(&mut self, e: &mut Expr) {
        let parent = self.here();
        let id = self.branches.len();
        let up = &self.branches[parent];
        let far = &self.branches[up.jump];
        // Joining two jumps of one length gives the skew-binary jump pointers.
        let even = up.depth - far.depth == far.depth - self.branches[far.jump].depth;
        self.branches.push(Branch {
            parent,
            jump: if even { far.jump } else { parent },
            depth: up.depth + 1,
            last: usize::MAX,
        });
        self.enter(id);
        self.visit(e);
        self.enter(parent);
        self.branches[id].last = self.branches.len() - 1;
    }

    fn here(&self) -> usize {
        self.spine[self.spine.len() - 1]
    }

    /// Makes `branch` the current one of the innermost chain. Returns the one it was in.
    fn enter(&mut self, branch: usize) -> usize {
        let top = self.spine.len() - 1;
        std::mem::replace(&mut self.spine[top], branch)
    }

    /// The innermost branch that contains both `first` and `last`.
    fn innermost(&self, first: usize, last: usize) -> usize {
        let mut id = first;
        while self.branches[id].last < last {
            let Branch { parent, jump, .. } = self.branches[id];
            id = if self.branches[jump].last < last {
                jump
            } else {
                parent
            };
        }
        id
    }
}

/// Puts the bindings back. It meets the branches in the order of [`Sinker::visit`], and so gives
/// them the same ids; a value that moved has no branches.
fn splice(e: &mut Expr, id: &mut usize, moved: &mut Moved) {
    if let Expr::Let { value, body, .. } = e {
        splice(body, id, moved);
        splice(value, id, moved);
        return;
    }
    for_each_part(e, &mut |part, is_branch| {
        if !is_branch {
            return splice(part, id, moved);
        }
        *id += 1;
        let bindings = moved.remove(id).unwrap_or_default();
        splice(part, id, moved);
        for (var, value) in bindings {
            let body = Box::new(std::mem::replace(part, unit()));
            *part = Expr::Let { var, value, body };
        }
    });
}

/// Applies `f` to every child of `e`, and tells it whether the child is a branch to sink into. The
/// arm of a `match` with one arm is not: it always runs.
fn for_each_part(e: &mut Expr, f: &mut impl FnMut(&mut Expr, bool)) {
    match e {
        Expr::If { cond, then, else_ } => {
            f(cond, false);
            f(then, true);
            f(else_, true);
        }
        Expr::Match { scrutinee, arms } if arms.len() > 1 => {
            f(scrutinee, false);
            for arm in arms {
                if let Some(guard) = &mut arm.guard {
                    f(guard, false);
                }
                f(&mut arm.body, true);
            }
        }
        _ => crate::tail::for_each_child_mut(e, &mut |child| f(child, false)),
    }
}

fn can_move(m: &Module, var: Local, value: &Expr) -> bool {
    matches!(
        value,
        Expr::Ctor { .. } | Expr::Tuple(_) | Expr::List { .. } | Expr::Concat(_)
    ) && is_total(value)
        && !may_hold_finalizer(m, m.locals[var].ty)
        && !reads_finalizer(m, value)
}

/// Whether evaluating `e` always gives a value and does nothing else.
fn is_total(e: &Expr) -> bool {
    match e {
        Expr::Lit(_) | Expr::Var(_) => true,
        Expr::Ctor { args, .. } | Expr::Tuple(args) => args.iter().all(is_total),
        Expr::List { elems, tail, .. } => {
            elems.iter().all(is_total) && tail.as_deref().is_none_or(is_total)
        }
        // A division may be a defect, and a structural comparison calls the `Eq` of the type.
        Expr::Binary { op, ty, lhs, rhs } => {
            !matches!(op, BinOp::Div | BinOp::Rem)
                && *ty != OpTy::Structural
                && is_total(lhs)
                && is_total(rhs)
        }
        // Any other type is shown by its `Show`, which may be a defect or not return.
        Expr::Concat(parts) => parts.iter().all(|part| match part {
            StrPart::Lit(_) => true,
            StrPart::Value(value, ty) => has_builtin_show(*ty) && is_total(value),
        }),
        _ => false,
    }
}

fn reads_finalizer(m: &Module, e: &Expr) -> bool {
    if let Expr::Var(v) = e {
        return may_hold_finalizer(m, m.locals[*v].ty);
    }
    let mut found = false;
    e.for_each_child(&mut |child| found |= reads_finalizer(m, child));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{
        arm, bin, call, call_value, if_, int, lambda, let_, list, match_, value_part, var,
    };
    use crate::ir::{FnType, Pat, TypeId};

    /// Runs the rule on `body` as the body of a function of `params` that returns `ret`.
    fn run(mut m: Module, params: Vec<Local>, ret: TypeId, body: Expr) -> (u32, Expr) {
        let f = m.declare("f", true);
        m.define(f, params, ret, body);
        let stats = sink(&mut m);
        crate::ir::verify(&m).expect("the rule made ill-formed IR");
        (stats.applied, m.functions[f].body.clone())
    }

    /// The value goes to the innermost branch, past the `let` of a call, and takes the value it is
    /// made from with it.
    #[test]
    fn a_chain_of_values_moves_to_the_innermost_branch() {
        let mut m = Module::new();
        let g = m.declare("g", false);
        m.define(g, vec![], TypeId::UNIT, unit());
        let c = m.local("c", TypeId::BOOL);
        let ints = m.list(TypeId::INT);
        let lists = m.list(ints);
        let (a, b) = (m.local("a", ints), m.local("b", lists));
        let u = m.local("u", TypeId::UNIT);
        let bind = |body| {
            let inner = list(
                TypeId::INT,
                vec![bin(BinOp::Mul, OpTy::Int, int(3), int(2))],
            );
            let_(a, inner, let_(b, list(ints, vec![var(a)]), body))
        };
        let choose = |b| {
            let none = || list(ints, vec![]);
            if_(var(c), if_(var(c), none(), b), none())
        };
        let before = bind(let_(u, call(g, vec![]), choose(var(b))));
        let (applied, after) = run(m, vec![c], lists, before);
        assert_eq!(applied, 2);
        assert_eq!(after, let_(u, call(g, vec![]), choose(bind(var(b)))));
    }

    #[test]
    fn a_value_that_more_than_one_branch_reads_stays() {
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let ints = m.list(TypeId::INT);
        let a = m.local("a", ints);
        let read = if_(var(c), var(a), var(a));
        let before = let_(a, list(TypeId::INT, vec![int(1)]), read);
        assert_eq!(run(m, vec![c], ints, before.clone()), (0, before));
    }

    /// The value of `b` reads `a` in the branch that `b` moves to, and `a` is also read outside it.
    #[test]
    fn a_value_moves_to_the_branch_that_holds_the_values_made_from_it() {
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let ints = m.list(TypeId::INT);
        let lists = m.list(ints);
        let (a, b) = (m.local("a", ints), m.local("b", lists));
        let none = || list(ints, vec![]);
        let of_a = || list(ints, vec![var(a)]);
        let bind_a = |body| let_(a, list(TypeId::INT, vec![int(1)]), body);
        let bind_b = |body| let_(b, of_a(), body);
        let choose = |b| if_(var(c), b, of_a());
        let before = bind_a(bind_b(if_(var(c), choose(var(b)), none())));
        let after = if_(var(c), bind_a(choose(bind_b(var(b)))), none());
        assert_eq!(run(m, vec![c], lists, before), (2, after));
    }

    /// The branches in a lambda may run more than once, and the arm of a `match` with one arm
    /// always runs.
    #[test]
    fn a_value_does_not_enter_a_lambda_or_a_single_arm() {
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let ints = m.list(TypeId::INT);
        let f = m.func(FnType::pure(vec![], ints));
        let a = m.local("a", ints);
        let none = || list(TypeId::INT, vec![]);
        let bind = |body| let_(a, list(TypeId::INT, vec![int(1)]), body);
        let choose = |e| if_(var(c), e, none());
        for read in [
            call_value(lambda(vec![], f, choose(var(a))), vec![]),
            match_(var(c), vec![arm(Pat::Wild, choose(var(a)))]),
        ] {
            let (m, before) = (m.clone(), bind(choose(read.clone())));
            assert_eq!(run(m, vec![c], ints, before), (1, choose(bind(read))));
        }
    }

    /// Many values under many branches, all read by one wide list in the innermost branch.
    #[test]
    fn many_values_move_through_nested_branches_in_order() {
        const N: usize = 50;
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let ints = m.list(TypeId::INT);
        let lists = m.list(ints);
        let values: Vec<Local> = (0..N).map(|_| m.local("a", ints)).collect();
        let bind = |body| {
            values.iter().rev().fold(body, |body, a| {
                let_(*a, list(TypeId::INT, vec![int(1)]), body)
            })
        };
        let nest = |body| (0..N).fold(body, |e, _| if_(var(c), e, list(ints, vec![])));
        let read = || list(ints, values.iter().map(|a| var(*a)).collect());
        let (applied, after) = run(m, vec![c], lists, bind(nest(read())));
        assert_eq!(applied, N as u32);
        assert_eq!(after, nest(bind(read())));
    }

    /// A division by zero, the `Show` of a user and a last drop that a program can observe happen
    /// also when the branch is not taken.
    #[test]
    fn a_value_whose_evaluation_can_be_observed_stays() {
        let mut m = Module::new();
        let c = m.local("c", TypeId::BOOL);
        let x = m.local("x", TypeId::INT);
        let ints = m.list(TypeId::INT);
        let f = m.func(FnType::pure(vec![], TypeId::INT));
        for (elem, value, applied) in [
            (TypeId::INT, bin(BinOp::Mul, OpTy::Int, int(1), var(x)), 1),
            (TypeId::INT, bin(BinOp::Div, OpTy::Int, int(1), var(x)), 0),
            (
                TypeId::STRING,
                Expr::Concat(vec![value_part(var(x), TypeId::INT)]),
                1,
            ),
            (
                TypeId::STRING,
                Expr::Concat(vec![value_part(list(TypeId::INT, vec![]), ints)]),
                0,
            ),
            (f, lambda(vec![], f, int(1)), 0),
        ] {
            let mut m = m.clone();
            let ty = m.list(elem);
            let t = m.local("t", ty);
            let read = if_(var(c), var(t), list(elem, vec![]));
            let before = let_(t, list(elem, vec![value]), read);
            let (sunk, _) = run(m, vec![c, x], ty, before.clone());
            assert_eq!(sunk, applied, "{before:?}");
        }
    }
}
