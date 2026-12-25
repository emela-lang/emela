//! Removing what finds a local exhaustion, for a target that has none yet.

use crate::ir::{Expr, FiberOp, Module};
use crate::tail::for_each_child_mut;

/// Removes the begin and the end of every with (`FiberOp::WithBegin`, `FiberOp::WithEnd`), so that a
/// target that does nothing for them gets no release, and no suspension points around it.
pub fn remove_with_ends(m: &mut Module) {
    for (_, f) in m.functions.iter_mut() {
        remove(&mut f.body);
    }
}

fn remove(e: &mut Expr) {
    for_each_child_mut(e, &mut remove);
    let Expr::With { binds, body } = e else {
        return;
    };
    binds.retain(|b| {
        !matches!(
            &b.value,
            Expr::Fiber {
                op: FiberOp::WithBegin,
                ..
            }
        )
    });
    if binds.is_empty() {
        *e = std::mem::replace(&mut **body, Expr::Lit(crate::ir::Lit::Unit));
    }
}
