//! Whether a program can suspend, decided again once its handlers are resolved.
//!
//! Lowering marks a function as suspending from its R: one that is given the handlers of a layer
//! may suspend if an operation of any of them does. With the handlers resolved and the unused ones
//! gone ([`crate::opt::handlers`]), often nothing that suspends is left. Such a program needs no
//! scheduler (`Rootstock.Scheduler`), as one whose functions were never marked.
//!
//! The decision is for the whole module: a program that suspends somewhere keeps every mark.
//!
//! `Exit.attempt` is a function of the scheduler, which asks two things of it: whether an interruption
//! unwinds the fiber, and to note that the program goes on after a defect. `Cause.raise` calls one too,
//! which asks it to note about a copy what is noted about the cause. A program that cannot suspend
//! has no fiber that is interrupted, so what else reads the notes and what would unwind are not
//! there: the answers are constants ([`ANSWERS`]), and the two need no scheduler.
//!
//! ```text
//! Preconditions: a monomorphic module, and the roots of the program alone, without the functions of
//!                the scheduler that the target calls ([`can_suspend`]); nothing they reach can
//!                suspend ([`answer`]), and the module made from them ([`clear_marks`])
//! Postconditions: the roots reach no function of the scheduler but those of [`KEPT`] and what they
//!                 ask ([`answer`]); no function, lambda or call is marked as suspending
//!                 ([`clear_marks`])
//! Preserves: everything observable. A mark says that a call may wait or stop at an interruption;
//!            without a call of a suspending external function, of a suspending function value or
//!            operation, or of the scheduler, no call waits. The one interruption there is unwinds the
//!            code that writes to a standard output whose reader has closed it, and it marks no fiber
//! Deopt: a call through a function value or a handler marked as suspending counts as one that
//!        suspends, and so does an exported function so marked, since the mark is part of what the
//!        host sees. Then the module stays as it is
//! ```

use rustc_hash::FxHashSet;

use crate::ir::{Callee, ErrorDisplay, Expr, FnId, Function, Lit, Module};
use crate::tail::for_each_child_mut;

/// The module of the scheduler written in Emela.
pub(crate) const SCHEDULER: &str = "Rootstock.Scheduler";

/// The functions of the scheduler that need nothing else of it but [`ANSWERS`].
const KEPT: [&str; 3] = ["attempt", "attempt_kept", "renew"];

/// What [`KEPT`] asks of the scheduler, with the value that the call has in a program that cannot
/// suspend.
const ANSWERS: [(&str, Lit); 3] = [
    ("is_unwound", Lit::Bool(false)),
    ("goes_on", Lit::Unit),
    ("keep_marks", Lit::Unit),
];

/// The name of a function of the scheduler in its module, without the type arguments of a copy.
fn of_scheduler(f: &Function) -> Option<&str> {
    let name = f.name.strip_prefix(SCHEDULER)?.strip_prefix('.')?;
    name.split('[').next()
}

fn answer_of(name: &str) -> Option<&'static Lit> {
    ANSWERS.iter().find(|(f, _)| *f == name).map(|(_, a)| a)
}

/// Whether [`answer`] looks for the calls of the function `name` of the scheduler.
pub(crate) fn is_answered(name: &str) -> bool {
    answer_of(name).is_some()
}

/// Whether a function that `roots` reach can suspend.
pub(crate) fn can_suspend(m: &Module, roots: &[FnId]) -> bool {
    // An HTTP service is started by the host, which waits for it.
    if m.http_service {
        return true;
    }
    let mut work = roots.to_vec();
    work.extend(m.error_display.values().filter_map(|d| match d {
        ErrorDisplay::Impl(f) => Some(*f),
        ErrorDisplay::Structure => None,
    }));
    let mut reached = FxHashSet::default();
    while let Some(f) = work.pop() {
        if !reached.insert(f) {
            continue;
        }
        let f = &m.functions[f];
        match of_scheduler(f) {
            Some(name) if answer_of(name).is_some() => continue,
            Some(name) if !KEPT.contains(&name) => return true,
            _ => {}
        }
        let seen_by_host = f.suspends && (f.external.is_some() || !f.host_exports.is_empty());
        if seen_by_host || suspends(&f.body, &mut work) {
            return true;
        }
    }
    false
}

/// Gives the [`ANSWERS`] in `m`, in which nothing can suspend.
pub(crate) fn answer(m: &mut Module) {
    for (_, f) in m.functions.iter_mut() {
        if let Some(answer) = of_scheduler(f).and_then(answer_of) {
            f.body = Expr::Lit(answer.clone());
        }
    }
}

/// Whether `e` contains something that suspends by itself: not a call of a function of the module,
/// which is added to `called` to be looked at too. An external function that suspends counts where it
/// is defined.
fn suspends(e: &Expr, called: &mut Vec<FnId>) -> bool {
    let here = match e {
        Expr::Fn { f, .. }
        | Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } => {
            called.push(*f);
            false
        }
        Expr::Call { suspends, .. } => *suspends,
        Expr::Fiber { op, .. } => op.suspends(),
        _ => false,
    };
    let mut any = here;
    e.for_each_child(&mut |c| any = any || suspends(c, called));
    any
}

/// Clears the marks of `m`, in which nothing can suspend.
pub(crate) fn clear_marks(m: &mut Module) {
    for (_, f) in m.functions.iter_mut() {
        f.suspends = false;
        clear(&mut f.body);
    }
}

fn clear(e: &mut Expr) {
    match e {
        Expr::Call { suspends, .. } | Expr::Lambda { suspends, .. } => *suspends = false,
        _ => {}
    }
    for_each_child_mut(e, &mut clear);
}
