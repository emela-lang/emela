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
//! Rule ID: tail suspend
//! Theory: tail call of a suspended computation: the continuation `λx. x` is left out
//! Equation: let v = call f(..) [on_suspend push frame] in return v   ⇒   let v = call f(..) in return v
//! Preconditions: the module is at Stage::RefCounted. The frame saves nothing, the value is the result
//!         of the function (or both are nothing) and has its type, and the landings of a defect and a
//!         failure only pass it on. The statement is the last one of the body, or of an arm of an
//!         `if` or a `switch` or of a `block` whose value the function returns.
//! Postconditions: a value that may suspend and has no edge is at such a place, which the verifier
//!         checks.
//! Preserves: evaluation order, effects, failures and suspension points. The frame around gets the
//!         input that it would have got, in the same word.
//! Deopt: anything else keeps its edge. So does a call whose result is dropped or that a reference
//!         outlives, since the frame releases it.
//! Budget: one walk of the statements in tail position; it only removes edges.
//! Measures: Stats::tail_suspends (the edges removed).
//! ```

use rustc_hash::FxHashSet;

use crate::heap::suspend::may_suspend;
use crate::ir::{
    Callee, Const, FnId, Function, Module, OnFail, Operand, SeqId, Stmt, StmtId, Term, Value, VarId,
};
use crate::repr::{Repr, repr_of};

/// Removes the edges. Returns their number.
pub(crate) fn run(m: &mut Module) -> u32 {
    let mut removed = 0;
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        for s in tail_suspensions(m, &m.functions[id]) {
            if let Stmt::Let { on_suspend, .. } = &mut m.functions[id].stmts[s]
                && on_suspend.take().is_some()
            {
                removed += 1;
            }
        }
    }
    removed
}

/// The statements of `f` whose suspension needs no frame of `f`.
pub(crate) fn tail_suspensions(m: &Module, f: &Function) -> FxHashSet<StmtId> {
    let mut out = FxHashSet::default();
    if f.suspends
        && let Some(body) = f.body
    {
        sequence(m, f, body, false, &mut FxHashSet::default(), &mut out);
    }
    out
}

/// Looks at the last statement of the sequence. `returned`: the function returns what the sequence
/// yields. `seen` ends the walk in a function whose sequences are not a tree: the verifier asks
/// before it has checked that.
fn sequence(
    m: &Module,
    f: &Function,
    id: SeqId,
    returned: bool,
    seen: &mut FxHashSet<SeqId>,
    out: &mut FxHashSet<StmtId>,
) {
    if !seen.insert(id) {
        return;
    }
    let seq = &f.seqs[id];
    let result = match &seq.term {
        Term::Return(vs) if f.results.is_none() => vs.first(),
        Term::Yield(v) if returned => v.as_ref(),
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
            ..
        } if may_suspend(value) => {
            if on_suspend.as_ref().is_none_or(|edge| edge.saved.is_empty())
                && gives(result, *dst)
                && has_result_type(m, f, *dst, value)
                && passes_failure_on(f, value)
                && on_defect.is_none_or(|landing| {
                    let landing = &f.seqs[landing];
                    landing.stmts.is_empty() && matches!(landing.term, Term::Unwind)
                })
            {
                out.insert(last);
            }
        }
        Stmt::If {
            dst, then, else_, ..
        } if gives(result, *dst) => {
            sequence(m, f, *then, true, seen, out);
            sequence(m, f, *else_, true, seen, out);
        }
        Stmt::Switch {
            dst,
            cases,
            default,
            ..
        } if gives(result, *dst) => {
            for body in cases.iter().map(|c| c.body).chain(*default) {
                sequence(m, f, body, true, seen, out);
            }
        }
        Stmt::Block { dst, body, .. } if gives(result, *dst) => {
            sequence(m, f, *body, true, seen, out);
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

/// Whether the value has the type that the function returns, so that the frame around takes the same
/// word from either.
fn has_result_type(m: &Module, f: &Function, dst: Option<VarId>, value: &Value) -> bool {
    match (dst, value) {
        (Some(d), _) => f.vars[d].ty == f.ret,
        // A result that nothing uses is released after the resumption.
        (
            None,
            Value::Call {
                callee: Callee::Direct(g),
                ..
            },
        ) => {
            repr_of(&m.core, m.functions[*g].ret) == Repr::Void
                && repr_of(&m.core, f.ret) == Repr::Void
        }
        (None, _) => false,
    }
}

/// Whether a failure of the value is the failure of the function.
fn passes_failure_on(f: &Function, value: &Value) -> bool {
    match value {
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
    }
}
