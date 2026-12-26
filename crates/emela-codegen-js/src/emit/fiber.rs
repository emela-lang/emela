//! Emits what the scheduler written in Emela (`Rootstock.Scheduler`) needs, and the operations on
//! causes.
//!
//! Each operation is a call of a runtime function. Code of a fiber is a generator, and a stop of it is
//! a `yield` that reaches `$runCode`, which steps the generator:
//!
//! ```js
//! function* park(wait$1) {
//!   …
//!   (yield);              // Kernel.stop()
//!   …
//! }
//! ```
//!
//! `Kernel.capture` follows the rules of a function value call: `$capture` returns a generator only
//! when its function does.
//!
//! The operations of the run-time scopes, waits and owners (`FiberOp::Scope`, …) are functions of the
//! scheduler here, so lowering for this target makes none of them.

use emela_core::{
    CAUSE_DIE, CAUSE_FAIL, EXIT_FAILURE, EXIT_SUCCESS, EnumId, Expr, FiberOp, FnId, KernelOp,
    Scheduler, VariantFields,
};

use super::Emitter;

impl Emitter<'_> {
    /// The JS expression of a fiber operation. A failure is not checked here.
    pub(super) fn fiber(&mut self, op: FiberOp, args: &[Expr]) -> String {
        assert_eq!(
            args.len(),
            op.arity(),
            "invalid IR: wrong number of arguments to fiber operation {}",
            op.name()
        );
        match op {
            FiberOp::Kernel(KernelOp::Capture { exit, .. }) => self.check_exit(exit),
            FiberOp::CauseKind { kind } => self.check_cause_kind(kind),
            _ => {}
        }
        let es: Vec<&Expr> = args.iter().collect();
        let vs = self.values_in_order(&es).join(", ");
        let f = match op {
            FiberOp::CauseKind { .. } => "$causeKind",
            FiberOp::CauseToString => "$causeToString",
            FiberOp::CauseRaise { .. } => "$causeRaise",
            FiberOp::Kernel(op) => match op {
                KernelOp::Stop => {
                    assert!(
                        self.generator,
                        "invalid IR: a stop in a function that does not suspend"
                    );
                    return "(yield)".to_owned();
                }
                KernelOp::Capture { suspends, .. } => {
                    let call = format!("{}({vs})", self.rt("$capture"));
                    if !suspends {
                        return call;
                    }
                    if !self.generator {
                        return self.in_place(&call);
                    }
                    return format!("(yield* {}({call}))", self.rt("$maybe"));
                }
                KernelOp::Recast { .. } => return vs,
                KernelOp::Code => "$code",
                KernelOp::RunCode => "$runCode",
                KernelOp::Launch => "$launchState",
                KernelOp::Enter => "$enter",
                KernelOp::Interruption { .. } => "$interruption",
                KernelOp::IsInterruption => "$isInterruption",
                KernelOp::AddNote => "$addNote",
                KernelOp::Marks => "$marks",
                KernelOp::WhenDone => "$whenDone",
                KernelOp::Cancel => "$cancel",
                KernelOp::Later => "$later",
            },
            _ => panic!(
                "invalid IR: the scheduler of the JS target has no fiber operation {}",
                op.name()
            ),
        };
        format!("{}({vs})", self.rt(f))
    }

    /// The value of `call`, which may give a generator, in a function that does not suspend. The
    /// scheduler runs it to its end in place, so nothing outside runs meanwhile (`[dyn.suspend]`).
    pub(super) fn in_place(&mut self, call: &str) -> String {
        format!("{}({call})", self.rt("$sync"))
    }

    /// The name of a function of the scheduler.
    pub(super) fn scheduler_fn(&self, f: impl FnOnce(&Scheduler) -> FnId) -> &str {
        let scheduler = self.m.scheduler.as_ref();
        self.fn_js(f(
            scheduler.expect("invalid IR: a program that may suspend has a scheduler")
        ))
    }

    /// The runtime builds `Exit` values as `{ $tag: 0 | 1, $0: … }`.
    fn check_exit(&self, exit: EnumId) {
        let def = &self.m.enums[exit];
        let ok = def.variants.len() == 2
            && [EXIT_SUCCESS, EXIT_FAILURE]
                .iter()
                .all(|&k| def.variants[k].fields == VariantFields::Positional(1));
        assert!(ok && !def.error, "invalid IR: Exit has the wrong shape");
    }

    /// The runtime returns `CauseKind` values as `{ $tag: k }`.
    fn check_cause_kind(&self, kind: EnumId) {
        let def = &self.m.enums[kind];
        let ok = def.variants.len() == 2
            && [CAUSE_FAIL, CAUSE_DIE]
                .iter()
                .enumerate()
                .all(|(i, &k)| i == k && def.variants[k].fields.is_empty());
        assert!(
            ok && !def.error,
            "invalid IR: CauseKind has the wrong shape"
        );
    }
}
