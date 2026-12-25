//! Projection: a field of a known constructor is the argument it was made with.
//!
//! An operation of a library vector wraps its array in a record, and the next one reads it back:
//! `let v = Vector(values: t) in … v.values …`. ι reduction needs the constructor in the scrutinee
//! of a `match`; a field read through a variable stays opaque to it.
//!
//! # Contract
//!
//! ```text
//! Rule ID: project
//! Theory: ι for a `let`-bound record
//! Equation: let x = C(a1, …, an) in E[x.i] → let x = C(a1, …, an) in E[ai]
//! Preconditions: the arguments are atoms (`flatten` names the others) and the type of x holds no
//!                finalizer. The field is read from x or from a variable bound to x, with the
//!                constructor C.
//! Postconditions: no field of such an x is read. A second run changes nothing.
//! Preserves: everything a program can observe: reading a field and reading an atom have no
//!            effect. The argument is in scope wherever x is. x may be dropped earlier, and its
//!            other fields with it, which only changes when memory is released: none of them
//!            holds a finalizer.
//! Deopt: a constructor with an argument that is not an atom, and a type that may hold a
//!        finalizer. The latter is counted in `RuleStats::deopt`.
//! Budget: a field read of two nodes or more becomes one node.
//! Measures: [`crate::opt::Stats::project`].
//! ```

use rustc_hash::FxHashMap;

use crate::ir::{CtorRef, Expr, Local, Module};
use crate::opt::RuleStats;
use crate::opt::elementwise::Context;

use super::subst::is_atom;

/// Replaces every read of a field of a known constructor in `e`.
pub(in crate::opt) fn project(m: &Module, cx: &mut Context, e: &mut Expr) -> RuleStats {
    let mut pass = Project {
        m,
        cx,
        made: FxHashMap::default(),
        same: FxHashMap::default(),
        stats: RuleStats::default(),
    };
    pass.walk(e);
    pass.stats
}

struct Project<'a> {
    m: &'a Module,
    cx: &'a mut Context,
    /// The constructor and the arguments of the locals bound to one.
    made: FxHashMap<Local, (CtorRef, Vec<Expr>)>,
    /// The local a copy stands for.
    same: FxHashMap<Local, Local>,
    stats: RuleStats,
}

impl Project<'_> {
    fn walk(&mut self, e: &mut Expr) {
        let mut at = e;
        while let Expr::Let { var, value, body } = at {
            self.walk(value);
            self.learn(*var, value);
            at = body;
        }
        crate::tail::for_each_child_mut(at, &mut |c| self.walk(c));
        let Expr::Field { base, ctor, index } = at else {
            return;
        };
        let Expr::Var(x) = **base else { return };
        if let Some((made, args)) = self.made.get(&self.original(x))
            && made == ctor
        {
            *at = args[*index].clone();
            self.stats.applied += 1;
        }
    }

    fn original(&self, x: Local) -> Local {
        self.same.get(&x).copied().unwrap_or(x)
    }

    /// Records what the reads of `x` may be replaced with. `value` has been walked.
    fn learn(&mut self, x: Local, value: &Expr) {
        match value {
            Expr::Var(y) => {
                self.same.insert(x, self.original(*y));
            }
            Expr::Ctor { ctor, args, .. } if args.iter().all(is_atom) => {
                if self.cx.holds_finalizer(self.m, self.m.locals[x].ty) {
                    self.stats.deopt += 1;
                } else {
                    self.made.insert(x, (*ctor, args.clone()));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::opt::testing::Arrays;

    fn run(a: &mut Arrays, params: Vec<Local>, body: Expr) -> (RuleStats, Expr) {
        let ret = a.floats();
        a.run(params, ret, body, |m, cx, e| project(m, cx, e))
    }

    /// `let v = Vector(t); let u = v; u.values` reads `t`.
    #[test]
    fn a_field_of_a_known_record_is_its_argument() {
        let mut a = Arrays::new();
        let (t, v, u) = (a.array("t"), a.record("v"), a.record("u"));
        let with = |a: &Arrays, end| let_(v, a.make(var(t)), let_(u, var(v), end));
        let before = with(&a, a.values(u));
        let (stats, body) = run(&mut a, vec![t], before);
        assert_eq!(stats.applied, 1);
        assert_eq!(body, with(&a, var(t)));
    }

    /// The record is a parameter, or its argument has no name yet.
    #[test]
    fn a_field_of_another_record_stays() {
        let mut a = Arrays::new();
        let (v, u, i) = (a.record("v"), a.record("u"), a.int("i"));
        let made = a.map_range(int(0), int(3), i, float(0.0));
        let named = let_(u, a.make(made), a.values(u));
        for before in [a.values(v), named] {
            let mut a = Arrays {
                m: a.m.clone(),
                ..a
            };
            let (stats, body) = run(&mut a, vec![v], before.clone());
            assert_eq!(stats.applied, 0);
            assert_eq!(body, before);
        }
    }
}
