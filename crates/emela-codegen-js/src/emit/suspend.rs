//! Emits suspension and resumption (spec 8.4, 14.5, 16.5).
//!
//! Suspending functions and lambdas (`Function::suspends`, `Expr::Lambda::suspends`) become
//! generators, and suspending calls (`Expr::Call::suspends`) are chained with `yield*`. An operation
//! is called like a function value ([`Emitter::maybe`]); its implementation returns its
//! result. An `@external suspend fn` waits in `host_wait` of the scheduler written in Emela, which
//! stops the generator with a `yield` that reaches the runtime (`$runCode`).
//!
//! ```js
//! function* greet(ev) {
//!   const clock = ev.Clock;
//!   ($isGenerator($came = clock.sleep(1000)) ? yield* $came : $came); // a suspend fn operation
//!   return (yield* fetch_name());            // a suspending function
//! }
//! ```
//!
//! A suspending call in a non-suspending function (R is Immediate, inside a `with` of a handler that
//! does not wait) does not get here: lowering gives it to the scheduler (`in_place`).
//!
//! A call of a suspend fn operation in a generator is a suspension point, where a pending
//! interruption takes effect (`[task.interrupt]`): `is_interrupting() && (yield* checkpoint())` of the
//! scheduler comes first.
//! Nothing else is put in front of a suspending call: a fiber runs until it waits (`[task.basic]`),
//! and what it waits for (join, an `@external suspend fn`, ...) is a suspension point itself.
//!
//! Why generators and not CPS: functions without suspending calls are emitted unchanged. A
//! `$Fail` comes back as the generator's return value just the same, and self tail call loops
//! (spec 16.3) need no `yield*` because `Recur` has replaced the call.

use emela_core::{Callee, Expr, FiberOp, KernelOp, Module};

use super::Emitter;
use super::effects::may_suspend;

impl Emitter<'_> {
    /// A call of `f` with evaluated `args` (JS expressions). `suspends` is
    /// `Expr::Call::suspends`.
    pub(super) fn suspending_call(
        &mut self,
        callee: &Callee,
        f: &str,
        args: &[String],
        suspends: bool,
    ) -> String {
        let call = format!("{f}({})", args.join(", "));
        match callee {
            Callee::Direct { f: id, .. } => {
                let target = &self.m.functions[*id];
                assert_eq!(
                    target.suspends, suspends,
                    "invalid IR: the call to `{}` disagrees with the function's suspends flag",
                    target.name
                );
                if !suspends {
                    return call;
                }
                self.in_generator();
                if self.hands_on {
                    return call;
                }
                format!("(yield* {call})")
            }
            // Function values and implementations of operations may turn out not to suspend;
            // `maybe` tells them apart.
            Callee::Indirect(_) | Callee::Op { .. } => {
                let point = match callee {
                    Callee::Op { effect, op, .. } => {
                        let def = &self.m.effects[*effect];
                        let suspend = def.ops[*op].suspend;
                        assert!(
                            suspends || !suspend,
                            "invalid IR: a call to the suspend fn operation `{}.{}` is marked as not suspending",
                            def.name,
                            def.ops[*op].name
                        );
                        suspend
                    }
                    _ => false,
                };
                if !suspends {
                    return call;
                }
                let call = self.maybe(&call);
                if point {
                    let point = self.scheduler_fn(|s| s.is_interrupting);
                    let checkpoint = self.scheduler_fn(|s| s.checkpoint);
                    return format!("({point}() && (yield* {checkpoint}()), {call})");
                }
                call
            }
        }
    }

    /// The value of a call that returns a generator if it turns out to suspend, and its value
    /// otherwise. `$came` is read right after it was written, before anything else runs, so one
    /// variable does for the module.
    pub(super) fn maybe(&mut self, call: &str) -> String {
        self.in_generator();
        if self.hands_on {
            return call.to_owned();
        }
        let is_generator = self.rt("$isGenerator");
        format!("({is_generator}($came = {call}) ? yield* $came : $came)")
    }
}

/// Whether every suspending call in the body of a function value is what the body returns.
///
/// Who calls a function value takes a generator or the value itself, and steps a generator at once
/// (`Emitter::maybe`, `$capture`, `$runCode`). So such a function does not need a generator of its
/// own: it returns what the call came back with, and the caller steps that. What comes before the
/// call runs at the same time either way.
pub(super) fn suspends_only_at_end(m: &Module, e: &Expr) -> bool {
    let at_end = |e: &Expr| suspends_only_at_end(m, e);
    let parts_stay = |e: &Expr| {
        let mut stays = true;
        e.for_each_child(&mut |c| stays = stays && !may_suspend(c));
        stays
    };
    match e {
        Expr::Let { value, body, .. } => !may_suspend(value) && at_end(body),
        Expr::If { cond, then, else_ } => !may_suspend(cond) && at_end(then) && at_end(else_),
        Expr::Match { scrutinee, arms } => {
            !may_suspend(scrutinee)
                && arms
                    .iter()
                    .all(|a| !a.guard.as_ref().is_some_and(may_suspend) && at_end(&a.body))
        }
        Expr::Loop { inits, body, .. } => !inits.iter().any(may_suspend) && at_end(body),
        Expr::Call {
            callee,
            suspends: true,
            ..
        } => {
            // An operation that waits checks for an interruption first, which is another call.
            let checks = matches!(callee, Callee::Op { effect, op, .. }
                if m.effects[*effect].ops[*op].suspend);
            !checks && parts_stay(e)
        }
        Expr::Fiber {
            op: FiberOp::Kernel(KernelOp::Capture { .. }),
            ..
        } => parts_stay(e),
        _ => !may_suspend(e),
    }
}
