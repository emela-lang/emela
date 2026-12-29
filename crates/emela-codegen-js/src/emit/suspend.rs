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
//! An arrow function cannot `yield`. A suspending lambda is an arrow that calls a generator of the top
//! level, which gets the variables that the lambda captures before its parameters:
//!
//! ```js
//! ((ev) => wait_twice$gen0(clock, ev))
//! ```
//!
//! A generator function in the place of the lambda would be simpler, but it has a prototype object of
//! its own, so each evaluation of the lambda would make one, and the engine makes the hidden class of
//! its generators when it is first called. Making such a function and calling it once took 1.5 µs on
//! Node.js 24 and 0.6 µs on Bun, and 0.1 µs and 0.05 µs with the arrow.
//!
//! Why generators and not CPS: functions without suspending calls are emitted unchanged. A
//! `$Fail` comes back as the generator's return value just the same, and self tail call loops
//! (`[target.tail-call]`) need no `yield*` because `Recur` has replaced the call.

use emela_core::opt::analysis::uses::free_vars;
use emela_core::{Callee, Expr, Local};

use super::Emitter;

impl Emitter<'_> {
    /// A suspending lambda. `ps` is the text of its parameters.
    pub(super) fn suspending_lambda(&mut self, params: &[Local], ps: &str, body: &Expr) -> String {
        let mut captured: Vec<Local> = free_vars(body)
            .into_iter()
            .filter(|x| !params.contains(x))
            .collect();
        captured.sort_unstable_by_key(|x| x.into_raw());
        let mut all: Vec<String> = captured.iter().map(|&x| self.local(x)).collect();
        if !params.is_empty() {
            all.push(ps.to_owned());
        }
        let all = all.join(", ");
        let name = self.generator_name();
        // Its place is before the generators of the lambdas in its body.
        let place = self.lifted.len();
        self.lifted.push(String::new());
        let indent = std::mem::take(&mut self.indent);
        let body = self.function_body(body);
        self.indent = indent;
        self.lifted[place] = format!("function* {name}({all}) {{\n{body}}}");
        if captured.is_empty() {
            name
        } else {
            format!("(({ps}) => {name}({all}))")
        }
    }

    /// A new name for a generator of the function that is emitted.
    fn generator_name(&mut self) -> String {
        loop {
            let name = format!("{}$gen{}", self.function, self.next_lifted);
            self.next_lifted += 1;
            if self.top_level_names.insert(name.clone()) {
                return name;
            }
        }
    }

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
