//! The Float variables of a loop that the engine should hold as numbers.
//!
//! An engine may hold a number as an object on the heap. V8 does so for a Float wherever it cannot
//! tell that the value is always a number, and it knows nothing about a parameter. The first value
//! of a loop variable is nearly always a parameter, because lowering makes a function of every
//! loop. In many small loops V8 finds out by itself. In a loop with a large body, or with another
//! loop inside, it makes an object for each Float that an iteration passes on, only for the next
//! iteration to read the number out of it.
//!
//! A unary plus on the first value says that the variable is a number. It changes nothing else: a
//! Float is a JS number, and `+x` is `x` for every number, `-0` and NaN included. It has no effect
//! on a loop that is entered once and runs long: V8 compiles that one from the middle, where it
//! does not see the first value.
//!
//! It would be a loss for a variable that the iterations hand to something that takes an object: an
//! argument of a call, a field, a capture. The object is then made there in every iteration, where
//! the variable would have held one already. [`held_as_numbers`] finds the variables that no
//! iteration uses so. A loop may still make one object for each such variable when it ends, which
//! costs time where a loop ends nearly always at its first test.

use std::collections::{BTreeMap, BTreeSet};

use emela_core::{Expr, Local, Module, OpTy, TypeId};

use super::has_recur;

/// Adds to `held` the loop variables in `e` that are a Float and that no iteration of their loop
/// needs as an object.
///
/// Such a variable is read only as an operand of an operator on Floats, or passed on for a variable
/// that is one too: by a `Recur`, by a `let`, or as what an inner loop starts with. What a path
/// that ends the loop does with it does not count: that happens once, not in every iteration.
///
/// The answer changes only how fast the loop runs, so every form that the walk does not know counts
/// as one that needs the object, and so does a suspension, which saves every live variable.
pub(super) fn held_as_numbers(m: &Module, e: &Expr, held: &mut BTreeSet<Local>) {
    // The inner loops first: a variable of the loop may be what one of them starts with.
    e.for_each_child(&mut |child| held_as_numbers(m, child, held));
    let Expr::Loop { vars, body, .. } = e else {
        return;
    };
    let float = |v: &Local| m.locals[*v].ty == TypeId::FLOAT;
    if !vars.iter().any(float) {
        return;
    }
    let mut walk = Iteration {
        held,
        at: vars.iter().enumerate().map(|(at, &v)| (v, at)).collect(),
        needs_object: vars.iter().map(|v| !float(v)).collect(),
        passed: Vec::new(),
        inner: Vec::new(),
    };
    walk.tail(body);
    let Iteration {
        mut needs_object,
        passed,
        ..
    } = walk;
    // A variable that is passed on for one that is held as an object becomes an object there.
    while let Some(&(from, _)) = passed
        .iter()
        .find(|&&(from, to)| needs_object[to] && !needs_object[from])
    {
        needs_object[from] = true;
    }
    let numbers = vars.iter().zip(needs_object).filter(|(_, object)| !object);
    held.extend(numbers.map(|(&v, _)| v));
}

/// Whether the engine sees from `init` itself that it is a number.
pub(super) fn is_number(init: &Expr) -> bool {
    matches!(
        init,
        Expr::Lit(_) | Expr::Binary { .. } | Expr::Unary { .. }
    )
}

/// What takes the value of an expression.
#[derive(Clone, Copy)]
enum Sink {
    /// An operator on Floats, or a variable of an inner loop that is held as a number.
    Number,
    /// The variable at this position of [`Iteration::needs_object`].
    Variable(usize),
    /// Anything else.
    Object,
}

/// A walk over what an iteration of a loop evaluates before it goes on to the next one.
struct Iteration<'a> {
    /// The variables held as numbers so far: those of every loop inside this one.
    held: &'a BTreeSet<Local>,
    /// The positions of the variables of the loop, and after them of those that a `let` binds.
    at: BTreeMap<Local, usize>,
    needs_object: Vec<bool>,
    /// The variables that a `Recur` or a `let` passes on as they are: from which position to which.
    passed: Vec<(usize, usize)>,
    /// The variables of each loop inside this one that the walk is in, the innermost last.
    inner: Vec<&'a [Local]>,
}

impl<'a> Iteration<'a> {
    /// `e`, in tail position of the loop body. Returns whether some path through it goes on to the
    /// next iteration; what the other paths evaluate does not count.
    fn tail(&mut self, e: &'a Expr) -> bool {
        match e {
            Expr::Recur(args) => {
                for (to, arg) in args.iter().enumerate() {
                    self.value(arg, Sink::Variable(to));
                }
                true
            }
            Expr::Let { var, value, body } => {
                let sink = self.bound(*var);
                let goes_on = self.tail(body);
                if goes_on {
                    self.value(value, sink);
                }
                goes_on
            }
            Expr::If { cond, then, else_ } => {
                // Both branches are walked, whatever the first one says.
                let goes_on = self.tail(then) | self.tail(else_);
                if goes_on {
                    self.value(cond, Sink::Object);
                }
                goes_on
            }
            Expr::Match { scrutinee, arms } => {
                let mut goes_on = false;
                for arm in arms {
                    goes_on |= self.tail(&arm.body);
                }
                if goes_on {
                    self.value(scrutinee, Sink::Object);
                    for guard in arms.iter().filter_map(|arm| arm.guard.as_ref()) {
                        self.value(guard, Sink::Object);
                    }
                }
                goes_on
            }
            _ => {
                let goes_on = has_recur(e);
                if goes_on {
                    self.needs_object.fill(true);
                }
                goes_on
            }
        }
    }

    /// `e`, whose value goes to `sink`.
    fn value(&mut self, e: &'a Expr, sink: Sink) {
        match e {
            Expr::Var(x) => {
                if let Some(&from) = self.at.get(x) {
                    match sink {
                        Sink::Number => {}
                        Sink::Variable(to) => self.passed.push((from, to)),
                        Sink::Object => self.needs_object[from] = true,
                    }
                }
            }
            Expr::Binary {
                ty: OpTy::Float,
                lhs,
                rhs,
                ..
            } => {
                self.value(lhs, Sink::Number);
                self.value(rhs, Sink::Number);
            }
            Expr::Unary {
                ty: OpTy::Float,
                operand,
                ..
            } => self.value(operand, Sink::Number),
            Expr::Let { var, value, body } => {
                let bound = self.bound(*var);
                self.value(value, bound);
                self.value(body, sink);
            }
            Expr::If { cond, then, else_ } => {
                self.value(cond, Sink::Object);
                self.value(then, sink);
                self.value(else_, sink);
            }
            Expr::Match { scrutinee, arms } => {
                self.value(scrutinee, Sink::Object);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.value(guard, Sink::Object);
                    }
                    self.value(&arm.body, sink);
                }
            }
            Expr::Loop { vars, inits, body } => {
                self.pass(inits, vars);
                self.inner.push(vars);
                self.value(body, sink);
                self.inner.pop();
            }
            // Of an inner loop: `tail` takes those of the loop itself.
            Expr::Recur(args) => match self.inner.last() {
                Some(vars) => self.pass(args, vars),
                None => self.needs_object.fill(true),
            },
            Expr::Lambda { body, .. } => self.captured(body),
            Expr::Call { suspends: true, .. } | Expr::Fiber { .. } => self.needs_object.fill(true),
            _ => e.for_each_child(&mut |child| self.value(child, Sink::Object)),
        }
    }

    /// What takes the value of a `let` that binds `x`.
    fn bound(&mut self, x: Local) -> Sink {
        let at = self.needs_object.len();
        self.at.insert(x, at);
        self.needs_object.push(false);
        Sink::Variable(at)
    }

    /// The values that an inner loop starts with or passes on for its `vars`.
    fn pass(&mut self, args: &'a [Expr], vars: &[Local]) {
        for (arg, var) in args.iter().zip(vars) {
            let sink = if self.held.contains(var) {
                Sink::Number
            } else {
                Sink::Object
            };
            self.value(arg, sink);
        }
    }

    /// The body of a function that the iteration makes: what it reads is captured.
    fn captured(&mut self, e: &Expr) {
        if let Expr::Var(x) = e
            && let Some(&at) = self.at.get(x)
        {
            self.needs_object[at] = true;
        }
        e.for_each_child(&mut |child| self.captured(child));
    }
}
