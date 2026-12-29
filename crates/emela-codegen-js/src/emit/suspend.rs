//! Emits suspension and resumption (`[effect.handler]`, `[dyn.suspend]`, `[target.impl-hint]`).
//!
//! Suspending functions and lambdas (`Function::suspends`, `Expr::Lambda::suspends`) become
//! generators, and suspending calls (`Expr::Call::suspends`) are chained with `yield*`. An operation
//! is called like a function value (`yield* $maybe(h.op(args))`); its implementation returns its
//! result. An `@external suspend fn` waits in `host_wait` of the scheduler written in Emela, which
//! stops the generator with a `yield` that reaches the runtime (`$runCode`).
//!
//! ```js
//! function* greet(ev) {
//!   const clock = ev.Clock;
//!   (yield* $maybe(clock.sleep(1000)));      // a suspend fn operation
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
//! (`[target.tail-call]`) need no `yield*` because `Recur` has replaced the call.

use emela_core::Callee;

use super::Emitter;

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
                format!("(yield* {call})")
            }
            // Function values and implementations of operations may turn out not to suspend;
            // `$maybe` tells them apart.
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
                self.in_generator();
                let maybe = self.rt("$maybe");
                let call = format!("(yield* {maybe}({call}))");
                if point {
                    let point = self.scheduler_fn(|s| s.is_interrupting);
                    let checkpoint = self.scheduler_fn(|s| s.checkpoint);
                    return format!("({point}() && (yield* {checkpoint}()), {call})");
                }
                call
            }
        }
    }
}
