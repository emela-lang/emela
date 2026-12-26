//! Let floating: the parts of a `let`-bound value get names in front of it.
//!
//! δ reduction copies the body of a callee into the value of a `let`, with a `let` for each
//! argument. The value then ends in the constructor or the loop that a later rule looks for, but
//! starts with other bindings, and an argument of the constructor is an expression that has no
//! name. When only a field of the result is used, the constructor has no name either. This rule puts
//! the bindings in one chain, in the order they are evaluated.
//!
//! # Contract
//!
//! ```text
//! Rule ID: flatten
//! Theory: let calculus (associativity of `let`, and naming an argument)
//! Equation: let x = (let y = v in b) in c → let y = v in let x = b in c
//!           let x = C(a, e) in c → let t = e in let x = C(a, t) in c    when e is not an atom
//!           let x = C(a, e).i in c → let r = C(a, e) in let x = r.i in c
//! Preconditions: the module is monomorphic, where a local is bound once, so y does not occur in
//!                c. The types of y and of r, and the type of the field that t names, hold no
//!                finalizer.
//! Postconditions: the value of a `let` is not a `let`, a `let`-bound constructor has only atoms (a
//!                 variable or a scalar literal) as arguments, and a `let`-bound field is not one
//!                 of a constructor, up to the first part that is declined. A second run changes
//!                 nothing.
//! Preserves: evaluation order, effects, failures, defects and suspension points: every part is
//!            evaluated once, in the order it was. Only the scope of y grows. A reference is
//!            dropped after its last read, not at the end of a scope, so no drop moves.
//! Deopt: a binding whose type may hold a finalizer stays where it is, with what follows it in the
//!        same value. It is counted in `RuleStats::deopt`.
//! Budget: the first form keeps the number of nodes, the others add a `let` and a read for each
//!         name.
//! Measures: [`crate::opt::Stats::flatten`].
//! ```

use crate::ir::{Expr, Lit, Local, Module, VariantFields};
use crate::opt::RuleStats;
use crate::opt::elementwise::Context;

use super::subst::is_atom;

/// Names the parts of every `let`-bound value in `e`.
pub(in crate::opt) fn flatten(m: &mut Module, cx: &mut Context, e: &mut Expr) -> RuleStats {
    let mut pass = Flatten {
        m,
        cx,
        stats: RuleStats::default(),
    };
    pass.walk(e);
    pass.stats
}

struct Flatten<'a> {
    m: &'a mut Module,
    cx: &'a mut Context,
    stats: RuleStats,
}

impl Flatten<'_> {
    /// Follows the chain of `let`s in a loop, so that a long one does not deepen the stack.
    fn walk(&mut self, e: &mut Expr) {
        let mut at = e;
        while let Expr::Let { value, .. } = at {
            self.walk(value);
            let mut parts = Vec::new();
            self.open(value, &mut parts);
            let moved = parts.len();
            if moved > 0 {
                let rest = std::mem::replace(at, Expr::Lit(Lit::Unit));
                *at = parts
                    .into_iter()
                    .rev()
                    .fold(rest, |body, (var, value)| Expr::Let {
                        var,
                        value: Box::new(value),
                        body: Box::new(body),
                    });
            }
            // The parts are flat already; go on after the `let` they were taken from.
            for _ in 0..=moved {
                let Expr::Let { body, .. } = at else {
                    unreachable!("the chain has a `let` for each part and the one they came from")
                };
                at = body;
            }
        }
        crate::tail::for_each_child_mut(at, &mut |c| self.walk(c));
    }

    /// Moves the bindings in front of `value`, and then the arguments of the constructor it is or
    /// the constructor it reads a field of, to `parts`, in evaluation order.
    fn open(&mut self, value: &mut Expr, parts: &mut Vec<(Local, Expr)>) {
        while let Expr::Let { var, .. } = value {
            if self.cx.holds_finalizer(self.m, self.m.locals[*var].ty) {
                self.stats.deopt += 1;
                return;
            }
            let Expr::Let {
                var,
                value: v,
                body,
            } = std::mem::replace(value, Expr::Lit(Lit::Unit))
            else {
                unreachable!("matched above")
            };
            parts.push((var, *v));
            *value = *body;
            self.stats.applied += 1;
        }
        if let Expr::Field { base, .. } = value {
            self.open(base, parts);
            let Expr::Ctor { ctor, ty_args, .. } = &**base else {
                return;
            };
            let ty = self.m.enum_type(ctor.enum_id, ty_args.clone());
            if self.cx.holds_finalizer(self.m, ty) {
                self.stats.deopt += 1;
                return;
            }
            let record = self.m.local("record", ty);
            parts.push((record, std::mem::replace(&mut **base, Expr::Var(record))));
            self.stats.applied += 1;
            return;
        }
        let Expr::Ctor {
            ctor,
            ty_args,
            args,
        } = value
        else {
            return;
        };
        for (k, arg) in args.iter_mut().enumerate() {
            if is_atom(arg) {
                continue;
            }
            let variant = self.m.variant(*ctor);
            let hint = match &variant.fields {
                VariantFields::Named(names) => names[k].clone(),
                _ => String::new(),
            };
            let field = variant.tys[k];
            let ty = self.m.types.subst(field, ty_args);
            if self.cx.holds_finalizer(self.m, ty) {
                // What follows must not be evaluated before this argument.
                self.stats.deopt += 1;
                return;
            }
            self.open(arg, parts);
            if is_atom(arg) {
                continue;
            }
            let name = self.m.local(&hint, ty);
            parts.push((name, std::mem::replace(arg, Expr::Var(name))));
            self.stats.applied += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::*;
    use crate::ir::{Type, TypeId};
    use crate::opt::testing::{Arrays, add};

    /// `let v = (let x = 1.0 in x + x) in v` becomes one chain.
    #[test]
    fn a_let_in_a_value_moves_in_front_of_it() {
        let mut a = Arrays::new();
        let (v, x) = (a.number("v"), a.number("x"));
        let inner = let_(x, float(1.0), add(var(x), var(x)));
        let (stats, body) = a.run(vec![], TypeId::FLOAT, let_(v, inner, var(v)), flatten);
        assert_eq!(stats.applied, 1);
        assert_eq!(
            body,
            let_(x, float(1.0), let_(v, add(var(x), var(x)), var(v)))
        );
    }

    /// An argument of a constructor that is not an atom gets the name of the field, and what is
    /// bound in it comes first.
    #[test]
    fn an_argument_of_a_constructor_gets_a_name() {
        let mut a = Arrays::new();
        let (v, x, i) = (a.record("v"), a.array("x"), a.int("i"));
        let made = a.map_range(int(0), int(3), i, float(0.0));
        let value = a.make(let_(x, made.clone(), a.set(var(x), int(0), float(1.0))));
        let ret = a.vector_type();
        let (stats, body) = a.run(vec![], ret, let_(v, value, var(v)), flatten);
        assert_eq!(stats.applied, 2);
        let Expr::Let {
            var: first,
            value,
            body,
        } = body
        else {
            panic!("a `let`")
        };
        assert_eq!((first, *value), (x, made));
        let Expr::Let {
            var: name,
            value,
            body,
        } = *body
        else {
            panic!("a `let`")
        };
        assert_eq!(a.m.locals[name].hint, "values");
        assert_eq!(*value, a.set(var(x), int(0), float(1.0)));
        assert_eq!(*body, let_(v, a.make(var(name)), var(v)));
    }

    /// `let y = Vector(let x = … in x).values`: the record gets a name, so that the field is one of
    /// a known constructor.
    #[test]
    fn a_record_that_a_field_is_read_from_gets_a_name() {
        let mut a = Arrays::new();
        let (x, y, i) = (a.array("x"), a.array("y"), a.int("i"));
        let made = a.map_range(int(0), int(3), i, float(0.0));
        let read = field(a.make(let_(x, made.clone(), var(x))), a.vector, 0);
        let ret = a.floats();
        let (stats, body) = a.run(vec![], ret, let_(y, read, var(y)), flatten);
        assert_eq!(stats.applied, 2);
        let Expr::Let {
            var: first,
            value,
            body,
        } = body
        else {
            panic!("a `let`")
        };
        assert_eq!((first, *value), (x, made));
        let Expr::Let {
            var: record,
            value,
            body,
        } = *body
        else {
            panic!("a `let`")
        };
        assert_eq!(*value, a.make(var(x)));
        assert_eq!(*body, let_(y, a.values(record), var(y)));
    }

    /// A binding whose type may hold a finalizer keeps its scope, and so does what follows it.
    #[test]
    fn a_binding_with_a_finalizer_stays() {
        let mut a = Arrays::new();
        let cell = a.m.intern(Type::Cell(TypeId::FLOAT));
        let c = a.m.local("c", cell);
        let (given, v, x) = (a.m.local("given", cell), a.number("v"), a.number("x"));
        let before = let_(v, let_(c, var(given), let_(x, float(1.0), var(x))), var(v));
        let (stats, body) = a.run(vec![given], TypeId::FLOAT, before.clone(), flatten);
        assert_eq!((stats.applied, stats.deopt), (0, 1));
        assert_eq!(body, before);
    }
}
