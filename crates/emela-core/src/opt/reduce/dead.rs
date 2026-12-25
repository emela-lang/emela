//! Removal of a `let` whose value is not read and does nothing.
//!
//! ζ reduction removes a binding that is not read when its value is trivial. After a loop over an
//! array is composed or a check is removed, larger values are left without a read: the size of
//! an array, an element, a record of names. This rule asks the effect analysis instead.
//!
//! # Contract
//!
//! ```text
//! Rule ID: dead
//! Theory: weakening
//! Equation: let x = v in e → e        when x does not occur in e and v is total
//! Preconditions: the effect analysis proves that v has no effect, failure, suspension or defect
//!                and does not diverge. Neither the type of x nor the type of a variable that v
//!                reads holds a finalizer.
//! Postconditions: the `let` is gone, and so is a binding that only v read. A second run changes
//!                 nothing.
//! Preserves: everything a program can observe. A variable that v read may be dropped earlier,
//!            which only changes when memory is released.
//! Deopt: a value that may do something stays. A type that may hold a finalizer is counted in
//!        `RuleStats::deopt`.
//! Budget: shrinks the expression.
//! Measures: [`crate::opt::Stats::dead`].
//! ```

use crate::ir::{Expr, Lit, Module};
use crate::opt::RuleStats;
use crate::opt::analysis::uses::{self, UseCounts};
use crate::opt::elementwise::Context;

/// Removes the dead bindings of `e`.
pub(in crate::opt) fn dead(m: &Module, cx: &mut Context, e: &mut Expr) -> RuleStats {
    let mut pass = Dead {
        m,
        cx,
        reads: uses::of_body(e),
        stats: RuleStats::default(),
    };
    pass.walk(e);
    pass.stats
}

struct Dead<'a> {
    m: &'a Module,
    cx: &'a mut Context,
    /// The reads that are left of each local.
    reads: UseCounts,
    stats: RuleStats,
}

impl Dead<'_> {
    /// Takes the chain of `let`s apart and puts it together again from its end, so that a binding
    /// is decided after everything that could read it.
    fn walk(&mut self, e: &mut Expr) {
        let mut chain = Vec::new();
        let mut rest = std::mem::replace(e, Expr::Lit(Lit::Unit));
        while let Expr::Let { var, value, body } = rest {
            chain.push((var, value));
            rest = *body;
        }
        crate::tail::for_each_child_mut(&mut rest, &mut |c| self.walk(c));
        for (var, mut value) in chain.into_iter().rev() {
            if self.reads.get(&var).is_none_or(|&n| n == 0) && self.cx.is_total(self.m, &value) {
                if !self.cx.holds_finalizer(self.m, self.m.locals[var].ty)
                    && self.cx.reads_plain_data(self.m, &value)
                {
                    self.forget(&value);
                    self.stats.applied += 1;
                    continue;
                }
                self.stats.deopt += 1;
            }
            self.walk(&mut value);
            rest = Expr::Let {
                var,
                value,
                body: Box::new(rest),
            };
        }
        *e = rest;
    }

    /// Takes the reads in `e`, which is removed, off the counts.
    fn forget(&mut self, e: &Expr) {
        if let Expr::Var(x) = e {
            if let Some(n) = self.reads.get_mut(x) {
                *n = n.saturating_sub(1);
            }
            return;
        }
        e.for_each_child(&mut |c| self.forget(c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::ir::{BinOp, Local, OpTy, Type, TypeId};
    use crate::opt::testing::Arrays;

    fn run(a: &mut Arrays, params: Vec<Local>, ret: TypeId, body: Expr) -> (RuleStats, Expr) {
        a.run(params, ret, body, |m, cx, e| dead(m, cx, e))
    }

    /// A size nothing reads goes, and with it the field and the record that only led to it.
    #[test]
    fn a_binding_nothing_reads_goes_with_what_it_read() {
        let mut a = Arrays::new();
        let (x, v, ys, n) = (a.array("x"), a.record("v"), a.array("ys"), a.int("n"));
        let size = let_(n, a.size(var(ys)), int(1));
        let before = let_(v, a.make(var(x)), let_(ys, a.values(v), size));
        let (stats, body) = run(&mut a, vec![x], TypeId::INT, before);
        assert_eq!(stats.applied, 3);
        assert_eq!(body, int(1));
    }

    /// The analysis of effects says of a mapped range that it may not end, so it stays.
    #[test]
    fn an_array_nothing_reads_stays() {
        let mut a = Arrays::new();
        let (t, i) = (a.array("t"), a.int("i"));
        let made = a.map_range(int(0), int(3), i, float(0.0));
        let before = let_(t, made, int(1));
        let (stats, body) = run(&mut a, vec![], TypeId::INT, before.clone());
        assert_eq!(stats.applied, 0);
        assert_eq!(body, before);
    }

    /// A value that may stop the program, one that is read and one with a finalizer stay.
    #[test]
    fn a_binding_that_does_something_stays() {
        let mut a = Arrays::new();
        let cell = a.m.intern(Type::Cell(TypeId::FLOAT));
        let (c, d) = (a.m.local("c", cell), a.m.local("d", cell));
        let (n, q, r) = (a.int("n"), a.int("q"), a.int("r"));
        let before = let_(
            q,
            bin(BinOp::Div, OpTy::Int, int(1), var(n)),
            let_(d, var(c), let_(r, var(n), var(r))),
        );
        let (stats, body) = run(&mut a, vec![n, c], TypeId::INT, before.clone());
        assert_eq!((stats.applied, stats.deopt), (0, 1));
        assert_eq!(body, before);
    }
}
