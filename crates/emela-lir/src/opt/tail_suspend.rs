//! Suspension points after which the function only returns.
//!
//! A function that comes back suspended pushes a frame, so that it can go on after the suspended
//! value ([`crate::heap::suspend`]). When all it does there is to return that value, the frame does
//! nothing: resuming it hands the input on to the frame around it, and the runtime does that as well
//! without it. This pass takes the edge away. The function then returns to its caller like after any
//! call, and the caller, which asks whether it came back suspended, does not look at the result. A
//! function without another edge is no state machine.
//!
//! # Contract
//!
//! ```text
//! Rule ID: tail-suspend
//! Theory: tail call of a suspended computation: the continuation `λx. x` is left out
//! Equation: let v = call f(..) [on_suspend push frame] in return v  →  let v = call f(..) in return v
//! Preconditions: the module is at Stage::StateMachines or later, with reference counts. The frame saves
//!         nothing, the value is the result of the function (or both are nothing), its type is the
//!         result type, and the landings of a defect and a failure only pass it on. The last
//!         statement of a sequence is looked at, and the arms of an `if`, a `switch` and the body of
//!         a `block` when what they yield is what the function returns.
//! Postconditions: a value that may suspend and has no edge is at such a place, which the verifier
//!         checks.
//! Preserves: everything a program can observe. The frame around gets the input that it would have got,
//!         in the same word.
//! Deopt: anything else keeps its edge.
//! Budget: shrinks the function.
//! Measures: [`Stats::tail_suspends`](super::Stats::tail_suspends).
//! ```

use rustc_hash::FxHashSet;

use super::Stats;
use crate::heap::suspend::may_suspend;
use crate::ir::{
    Callee, Const, FnId, Function, Module, OnFail, Operand, SeqId, Stmt, StmtId, Term, Value, VarId,
};
use crate::repr::{Repr, repr_of};

/// Removes the edges.
pub(crate) fn run(m: &mut Module) -> Stats {
    let mut stats = Stats::default();
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        for s in tail_suspensions(m, &m.functions[id]) {
            if let Stmt::Let { on_suspend, .. } = &mut m.functions[id].stmts[s]
                && on_suspend.take().is_some()
            {
                stats.tail_suspends += 1;
            }
        }
    }
    stats
}

/// The statements of `f` whose suspension needs no frame of `f`.
pub(crate) fn tail_suspensions(m: &Module, f: &Function) -> FxHashSet<StmtId> {
    let mut out = FxHashSet::default();
    if f.suspends
        && let Some(body) = f.body
    {
        sequence(m, f, body, false, &mut out);
    }
    out
}

/// `returned`: the function returns what the sequence yields.
fn sequence(m: &Module, f: &Function, id: SeqId, returned: bool, out: &mut FxHashSet<StmtId>) {
    let seq = &f.seqs[id];
    let result = match &seq.term {
        Term::Return(v) => v,
        Term::Yield(v) if returned => v,
        _ => return,
    };
    let Some(&last) = seq.stmts.last() else {
        return;
    };
    match &f.stmts[last] {
        Stmt::Let {
            dst,
            value,
            on_defect,
            on_suspend,
        } if may_suspend(value) => {
            let same_type = match (dst, value) {
                (Some(d), _) => f.vars[*d].ty == f.ret,
                // A result that nothing uses is released after the resumption.
                (None, Value::Call { callee, .. }) => matches!(callee, Callee::Direct(g)
                    if repr_of(&m.core, m.functions[*g].ret) == Repr::Void),
                (None, _) => false,
            };
            let fails_on = match value {
                Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } => match on_fail {
                    None => true,
                    Some(OnFail::Handle { error, body }) => {
                        let landing = &f.seqs[*body];
                        landing.stmts.is_empty()
                            && matches!(&landing.term, Term::Fail(Operand::Var(e)) if e == error)
                    }
                    Some(_) => false,
                },
                _ => false,
            };
            let defect_on = on_defect.is_none_or(|landing| {
                let landing = &f.seqs[landing];
                landing.stmts.is_empty() && matches!(landing.term, Term::Unwind)
            });
            if on_suspend.as_ref().is_none_or(|edge| edge.saved.is_empty())
                && gives(result.as_ref(), *dst)
                && same_type
                && fails_on
                && defect_on
            {
                out.insert(last);
            }
        }
        Stmt::If {
            dst, then, else_, ..
        } if gives(result.as_ref(), *dst) => {
            sequence(m, f, *then, true, out);
            sequence(m, f, *else_, true, out);
        }
        Stmt::Switch {
            dst,
            cases,
            default,
            ..
        } if gives(result.as_ref(), *dst) => {
            for body in cases.iter().map(|c| c.body).chain(*default) {
                sequence(m, f, body, true, out);
            }
        }
        Stmt::Block { dst, body, .. } if gives(result.as_ref(), *dst) => {
            sequence(m, f, *body, true, out);
        }
        _ => {}
    }
}

/// Whether the result is what the last statement defined, or both are nothing.
fn gives(result: Option<&Operand>, dst: Option<VarId>) -> bool {
    match (result, dst) {
        (Some(Operand::Var(v)), Some(d)) => *v == d,
        (None | Some(Operand::Const(Const::Unit)), None) => true,
        _ => false,
    }
}
