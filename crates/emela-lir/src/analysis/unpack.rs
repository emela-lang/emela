//! Statements that read fields out of an object and then give the object up.
//!
//! A match on a value that is not used afterwards reads the fields, counts each of them, and drops the
//! object. When the object had one reference, the drop frees it and takes the counts back. So nothing
//! has to be counted then: the fields move out of the object, and only its block is released. This
//! saves the writes, and above all it does not touch the objects that the fields refer to, which need
//! not be in the cache.
//!
//! ```text
//! let head = list_head xs        let head = list_head xs
//! dup head                       let tail = list_tail xs
//! let tail = list_tail xs   =>   if count(xs) == 1: clear the two slots, free xs
//! dup tail                       else: dup head; dup tail; drop xs
//! drop xs
//! ```
//!
//! ```text
//! Analysis ID: unpack (read-only)
//! Domain / lattice: a run of statements, or no answer
//! Transfer: from a statement that reads a field of an object, over the reads of fields of the same
//!           object and the dups of what they read, up to the drop of the object.
//! Soundness: the statements of the run only read the object and count, so the counts can move to its
//!            end. Each moved variable holds the reference in its slot, and no slot is moved twice.
//!            A count of one means that the drop frees the object, and nothing else can see its slots.
//! Deopt (unknown): any other statement ends the run without an answer; the statements are emitted one
//!                  by one.
//! Consumers: the C and the WASM backend. They still check that the object and the moved variables are
//!            references in their representation (a value held by value has no count).
//! ```

use crate::ir::{Function, Stmt, StmtId, Value, VarId};
use crate::repr::Repr;

/// A run of statements that takes an object apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpack {
    /// The number of statements, the drop included.
    pub len: usize,
    /// The object that is given up.
    pub base: VarId,
    /// The slots whose reference moves, with the variable that gets it.
    pub moved: Vec<(usize, VarId)>,
}

/// The run that starts at the first statement of `stmts`, if there is one.
pub fn unpack(f: &Function, stmts: &[StmtId]) -> Option<Unpack> {
    let (base, ..) = read(f, *stmts.first()?)?;
    let mut read_here: Vec<(usize, VarId)> = Vec::new();
    let mut moved: Vec<(usize, VarId)> = Vec::new();
    for (i, &s) in stmts.iter().enumerate() {
        match &f.stmts[s] {
            Stmt::Let { .. } => {
                let (from, slot, dst) = read(f, s)?;
                if from != base {
                    return None;
                }
                read_here.push((slot, dst));
            }
            Stmt::Dup(v) => {
                let &(slot, _) = read_here.iter().find(|(_, d)| d == v)?;
                if f.vars[*v].repr != Repr::Ref || moved.iter().any(|(s, _)| *s == slot) {
                    return None;
                }
                moved.push((slot, *v));
            }
            Stmt::Drop(v) if *v == base && !moved.is_empty() => {
                return Some(Unpack {
                    len: i + 1,
                    base,
                    moved,
                });
            }
            _ => return None,
        }
    }
    None
}

/// The object, the slot and the variable of a statement that reads a field.
fn read(f: &Function, s: StmtId) -> Option<(VarId, usize, VarId)> {
    let Stmt::Let {
        dst: Some(dst),
        value,
        on_defect: None,
        on_suspend: None,
    } = &f.stmts[s]
    else {
        return None;
    };
    let (base, slot) = match value {
        Value::Field { base, index, .. } | Value::TupleGet { base, index } => (*base, *index),
        Value::ListHead(base) => (*base, 0),
        Value::ListTail(base) => (*base, 1),
        _ => return None,
    };
    (*dst != base).then_some((base, slot, *dst))
}
