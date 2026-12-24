//! Copy propagation into the loops of `ArrayMapRange`.
//!
//! ζ reduction ([`super::zeta`]) removes `let x = y` only when y is bound in the lambda of the
//! `let`, because on JS a read of a captured variable costs more than a read of a local. The
//! function of an `ArrayMapRange` is the body of a loop that runs where it is written, and every
//! rule after this one looks for the array and the counter themselves: `let a = t in load(a, i)`
//! hides that `t` is read. This rule therefore also copies into that lambda.
//!
//! # Contract
//!
//! ```text
//! Rule ID: copy
//! Theory: let calculus (copy propagation)
//! Equation: let x = v in e → e[x := v]        when v is a variable or a scalar literal
//! Preconditions: the module is monomorphic, where a local is bound once. A variable v has a type
//!                that holds no finalizer, and no lambda lies between its binder and the `let`,
//!                other than the literal function of an ArrayMapRange.
//! Postconditions: the `let` is gone and every read of x reads v. A second run changes nothing.
//! Preserves: everything a program can observe: reading a variable or a literal has no effect.
//!            The value of v is dropped after the last read of either name, as before.
//! Deopt: any other value, a type that may hold a finalizer and a variable from outside another
//!        lambda. The last two are counted in `RuleStats::deopt`.
//! Budget: non-increasing: a read is replaced by an atom and the `let` disappears.
//! Measures: [`crate::opt::Stats::copy`].
//! ```

use rustc_hash::FxHashMap;

use crate::intrinsics::Builtin;
use crate::ir::{Expr, Lit, Local, Module};
use crate::opt::RuleStats;
use crate::opt::elementwise::Context;

use super::subst::{for_each_binder, is_atom};

/// Propagates the copies in `e`.
pub(in crate::opt) fn copy(m: &Module, cx: &mut Context, e: &mut Expr) -> RuleStats {
    let mut pass = Copy {
        m,
        cx,
        values: FxHashMap::default(),
        depths: FxHashMap::default(),
        stats: RuleStats::default(),
    };
    pass.walk(e, 0);
    pass.stats
}

struct Copy<'a> {
    m: &'a Module,
    cx: &'a mut Context,
    /// What each removed variable reads as.
    values: FxHashMap<Local, Expr>,
    /// The number of lambdas around the binder of each local, without the functions of
    /// `ArrayMapRange`. A parameter of the function has no entry and is at 0.
    depths: FxHashMap<Local, u32>,
    stats: RuleStats,
}

impl Copy<'_> {
    fn walk(&mut self, e: &mut Expr, depth: u32) {
        let mut at = e;
        while let Expr::Let { var, value, .. } = at {
            self.walk(value, depth);
            if self.is_copy(value, depth) {
                self.values.insert(*var, (**value).clone());
                self.stats.applied += 1;
                let Expr::Let { body, .. } = std::mem::replace(at, Expr::Lit(Lit::Unit)) else {
                    unreachable!("matched above")
                };
                *at = *body;
            } else {
                self.depths.insert(*var, depth);
                let Expr::Let { body, .. } = at else {
                    unreachable!("matched above")
                };
                at = body;
            }
        }
        if let Expr::Var(x) = at {
            if let Some(value) = self.values.get(x) {
                *at = value.clone();
            }
            return;
        }
        let inside = depth + u32::from(matches!(at, Expr::Lambda { .. }));
        for_each_binder(at, &mut |x| {
            self.depths.insert(x, inside);
        });
        if let Expr::Builtin {
            op: Builtin::ArrayMapRange,
            args,
            ..
        } = at
            && let [lo, hi, Expr::Lambda { params, body, .. }] = args.as_mut_slice()
        {
            self.walk(lo, depth);
            self.walk(hi, depth);
            for &mut p in params {
                self.depths.insert(p, depth);
            }
            self.walk(body, depth);
            return;
        }
        crate::tail::for_each_child_mut(at, &mut |c| self.walk(c, inside));
    }

    /// Whether a `let` at `depth` may be replaced by its value. The value has been walked, so a
    /// variable in it is not itself a copy that was removed.
    fn is_copy(&mut self, value: &Expr, depth: u32) -> bool {
        let Expr::Var(y) = value else {
            return is_atom(value);
        };
        let here = self.depths.get(y).copied().unwrap_or(0) == depth;
        let copied = here && !self.cx.holds_finalizer(self.m, self.m.locals[*y].ty);
        self.stats.deopt += u32::from(!copied);
        copied
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::ir::{FnType, Type, TypeId};
    use crate::opt::testing::Arrays;

    /// A copy of an array from outside the loop, and one of a literal.
    #[test]
    fn a_copy_goes_into_the_function_of_a_mapped_range() {
        let mut a = Arrays::new();
        let (x, y, n, i) = (a.array("x"), a.array("y"), a.int("n"), a.int("i"));
        let read = let_(y, var(x), a.load(y, i));
        let body = a.map_range(int(0), var(n), i, read);
        let ret = a.floats();
        let (stats, body) = a.run(vec![x], ret, let_(n, int(3), body), |m, cx, e| {
            copy(m, cx, e)
        });
        assert_eq!(stats.applied, 2);
        let read = a.load(x, i);
        assert_eq!(body, a.map_range(int(0), int(3), i, read));
    }

    /// In a lambda that is a value, the copy is a local and what it names is captured.
    #[test]
    fn a_copy_of_a_captured_variable_stays_in_a_lambda() {
        let mut a = Arrays::new();
        let (x, y) = (a.array("x"), a.array("y"));
        let floats = a.floats();
        let ty = a.m.func(FnType::pure(vec![], floats));
        let before = lambda(vec![], ty, let_(y, var(x), var(y)));
        let (stats, body) = a.run(vec![x], ty, before.clone(), |m, cx, e| copy(m, cx, e));
        assert_eq!((stats.applied, stats.deopt), (0, 1));
        assert_eq!(body, before);
    }

    /// Another value is not a copy, and one with a finalizer keeps both names.
    #[test]
    fn another_value_stays() {
        let mut a = Arrays::new();
        let cell = a.m.intern(Type::Cell(TypeId::FLOAT));
        let (c, d) = (a.m.local("c", cell), a.m.local("d", cell));
        let (x, n) = (a.array("x"), a.int("n"));
        let size = a.size(var(x));
        let used =
            a.m.func(FnType::pure(vec![cell, TypeId::INT], TypeId::NEVER));
        let f = a.m.local("f", used);
        let end = call_value(var(f), vec![var(d), var(n)]);
        let before = let_(n, size, let_(d, var(c), end));
        let (stats, body) = a.run(vec![x, c, f], TypeId::NEVER, before.clone(), |m, cx, e| {
            copy(m, cx, e)
        });
        assert_eq!((stats.applied, stats.deopt), (0, 1));
        assert_eq!(body, before);
    }
}
