//! The concatenations that may take over their first part.

use emela_core::Builtin;

use crate::ir::{Function, Operand, RuntimeOp, Stmt, StmtId, Value, VarId};

/// `dst = concat(a, rest…)`, consuming `a` and borrowing the rest. A part of `rest` can be `a`
/// itself, or hold the same String at run time.
pub struct OwnedAppend<'a> {
    pub dst: VarId,
    /// Every part in order; the first one is the variable the append consumes.
    pub parts: &'a [Operand],
    /// The drop of the first part, which the append does.
    pub drop: StmtId,
}

/// The statement at the start of `stmts` (the rest of a sequence) as an append that consumes its
/// first part, when it is a `String.append` or a `concat` and the first part is dropped in the run
/// of drops directly after it. A backend emits it as an append that grows a uniquely owned String
/// in place, so a loop that appends to an accumulator is linear instead of quadratic, and leaves
/// [`OwnedAppend::drop`] out.
///
/// The drop moves up over other drops only. That changes nothing: the first part has a reference of
/// its own, and freeing a String runs nothing. A drop that takes a value apart ends the run,
/// because a variable it moves out has no reference of its own before it.
pub fn owned_append<'a>(f: &'a Function, stmts: &[StmtId]) -> Option<OwnedAppend<'a>> {
    let (&first, after) = stmts.split_first()?;
    let Stmt::Let {
        dst: Some(dst),
        value:
            Value::Builtin {
                op: Builtin::StringAppend,
                args: parts,
            }
            | Value::Runtime {
                op: RuntimeOp::Concat,
                args: parts,
            },
        on_defect: None,
        on_suspend: None,
        ..
    } = &f.stmts[first]
    else {
        return None;
    };
    let Some(Operand::Var(a)) = parts.first() else {
        return None;
    };
    let drop = after
        .iter()
        .copied()
        .take_while(|s| matches!(f.stmts[*s], Stmt::Drop(_)) && !f.unpacks.contains_key(s))
        .find(|&s| f.stmts[s] == Stmt::Drop(*a))?;
    Some(OwnedAppend {
        dst: *dst,
        parts,
        drop,
    })
}

#[cfg(test)]
mod tests {
    use emela_core::TypeId;

    use super::*;
    use crate::ir::{Unpack, VarData};
    use crate::repr::Repr;

    /// `[r = concat(a, b, a); drop b; drop a; drop c]` with `a`, `b`, `c` and `r`.
    fn concat_then_drops() -> (Function, [VarId; 4], Vec<StmtId>) {
        let mut f = Function::new("f");
        let vars @ [a, b, c, r] = ["a", "b", "c", "r"].map(|hint| {
            f.vars.alloc(VarData {
                hint: hint.into(),
                repr: Repr::Ref,
                ty: TypeId::STRING,
            })
        });
        let concat = Stmt::Let {
            dst: Some(r),
            dsts: Vec::new(),
            value: Value::Runtime {
                op: RuntimeOp::Concat,
                args: [a, b, a].map(Operand::Var).to_vec(),
            },
            on_defect: None,
            on_suspend: None,
        };
        let stmts = [concat, Stmt::Drop(b), Stmt::Drop(a), Stmt::Drop(c)];
        let stmts = stmts.map(|s| f.stmts.alloc(s)).to_vec();
        (f, vars, stmts)
    }

    #[test]
    fn a_drop_of_the_first_part_is_found_after_other_drops() {
        let (f, [.., r], stmts) = concat_then_drops();
        let append = owned_append(&f, &stmts).expect("the first part dies");
        assert_eq!((append.dst, append.drop), (r, stmts[2]));
        assert!(owned_append(&f, &stmts[1..]).is_none());
    }

    #[test]
    fn only_the_run_of_drops_directly_after_counts() {
        let (mut f, [_, b, ..], stmts) = concat_then_drops();
        f.stmts[stmts[1]] = Stmt::Dup(b);
        assert!(owned_append(&f, &stmts).is_none());
    }

    /// `drop b` moves `a` out of `b`: before it, the reference to `a` is the one in `b`.
    #[test]
    fn a_drop_that_takes_a_value_apart_ends_the_run() {
        let (mut f, [a, ..], stmts) = concat_then_drops();
        let unpack = Unpack {
            slots: 1,
            moved: vec![(0, a)],
            rest: Vec::new(),
            cell: None,
        };
        f.unpacks.insert(stmts[1], unpack);
        assert!(owned_append(&f, &stmts).is_none());
    }
}
