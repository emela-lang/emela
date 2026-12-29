//! Whether a program can suspend, decided again once its handlers are resolved.
//!
//! Lowering marks a function as suspending from its R: one that is given the handlers of a layer
//! may suspend if an operation of any of them does. With the handlers resolved and the unused ones
//! gone ([`crate::opt::handlers`]), often nothing that suspends is left. Such a program needs no
//! scheduler (`Rootstock.Scheduler`), as one whose functions were never marked.
//!
//! The decision is for the whole module: a program that suspends somewhere keeps every mark.
//!
//! ```text
//! Preconditions: a monomorphic module, and the roots of the program alone, without the functions of
//!                the scheduler that the target calls ([`can_suspend`]); a module made from those roots
//!                when nothing they reach can suspend ([`clear_marks`])
//! Postconditions: no function, lambda or call is marked as suspending ([`clear_marks`])
//! Preserves: everything observable. A mark says that a call may wait or stop at an interruption;
//!            without a call of a suspending external function, of a suspending function value or
//!            operation, or of the scheduler, no call waits and nothing makes an interruption
//! Deopt: a call through a function value or a handler marked as suspending counts as one that
//!        suspends, and so does an exported function so marked, since the mark is part of what the
//!        host sees. Then the module stays as it is
//! ```

use rustc_hash::FxHashSet;

use crate::ir::{Callee, ErrorDisplay, Expr, FnId, Module};
use crate::tail::for_each_child_mut;

/// The module of the scheduler written in Emela.
pub(crate) const SCHEDULER: &str = "Rootstock.Scheduler";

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
        let of_scheduler = f
            .name
            .strip_prefix(SCHEDULER)
            .is_some_and(|name| name.starts_with('.'));
        let seen_by_host = f.suspends && (f.external.is_some() || !f.host_exports.is_empty());
        if of_scheduler || seen_by_host || suspends(&f.body, &mut work) {
            return true;
        }
    }
    false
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
