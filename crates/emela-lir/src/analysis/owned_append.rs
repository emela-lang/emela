//! Owned `String.append` analysis, shared by native backends.
//!
//! `String.append(a, b)` normally reads `a` and allocates a fresh string for the result. When the
//! next statement in the same sequence drops `a` and nothing between them observes `a`, the append
//! can consume `a` instead: a uniquely owned `a` grows in place through `em_string_append_owned`,
//! turning an append loop from quadratic into linear. The two statements are lowered as one call to
//! keep the drop at the same point and avoid a second reference to `a`.
//!
//! The result is a map from the `StmtId` of each eligible `String.append` to the `StmtId` of its
//! paired `Drop`, so a backend can skip the drop when it emits the owned call.

use emela_core::Builtin;
use rustc_hash::FxHashMap;

use crate::ir::{FnId, Function, Module, Operand, Stmt, StmtId, Value};

#[derive(Debug, Clone, Default)]
pub struct OwnedAppends {
    by_fn: FxHashMap<FnId, FxHashMap<StmtId, StmtId>>,
}

impl OwnedAppends {
    /// Finds every `String.append` immediately followed by the drop of its first argument.
    pub fn analyze(module: &Module) -> Self {
        let mut by_fn = FxHashMap::default();
        for (fid, f) in module.functions.iter() {
            let mut pairs = FxHashMap::default();
            for (_, seq) in f.seqs.iter() {
                let mut i = 0;
                while let Some(&first) = seq.stmts.get(i) {
                    if let Some(&second) = seq.stmts.get(i + 1)
                        && let Some(drop) = append_pair(f, first, second)
                    {
                        pairs.insert(first, drop);
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            if !pairs.is_empty() {
                by_fn.insert(fid, pairs);
            }
        }
        OwnedAppends { by_fn }
    }

    /// The `Drop` statement consumed together with the owned append at `stmt`, if any.
    pub fn paired_drop(&self, f: FnId, stmt: StmtId) -> Option<StmtId> {
        self.by_fn
            .get(&f)
            .and_then(|pairs| pairs.get(&stmt))
            .copied()
    }

    /// Whether `stmt` in `f` is an owned `String.append`.
    pub fn contains(&self, f: FnId, stmt: StmtId) -> bool {
        self.paired_drop(f, stmt).is_some()
    }
}

fn append_pair(f: &Function, first: StmtId, second: StmtId) -> Option<StmtId> {
    let Stmt::Let {
        dst: Some(dst),
        value: Value::Builtin {
            op: Builtin::StringAppend,
            args,
        },
        on_defect: None,
        on_suspend: None,
    } = &f.stmts[first]
    else {
        return None;
    };
    let [Operand::Var(a), b] = args.as_slice() else {
        return None;
    };
    if !matches!(f.stmts[second], Stmt::Drop(d) if d == *a)
        || matches!(b, Operand::Var(v) if v == a)
        || *dst == *a
        || f.reuse.contains_key(&first)
    {
        return None;
    }
    Some(second)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Seq, Term, VarData};
    use crate::{Const, Repr, VarId};
    use emela_core::TypeId;

    fn append_stmt(dst: VarId, a: VarId, b: Operand) -> Stmt {
        Stmt::Let {
            dst: Some(dst),
            value: Value::Builtin {
                op: Builtin::StringAppend,
                args: vec![Operand::Var(a), b],
            },
            on_defect: None,
            on_suspend: None,
        }
    }

    fn v(i: u32) -> VarId {
        VarId::from_raw(la_arena::RawIdx::from(i))
    }

    fn s(i: u32) -> StmtId {
        StmtId::from_raw(la_arena::RawIdx::from(i))
    }

    fn module_with(stmts: Vec<Stmt>) -> (Module, FnId) {
        let mut m = Module::new(emela_core::Module::new());
        let mut f = Function::new("f");
        for hint in ["a", "b", "r"] {
            f.vars.alloc(VarData {
                hint: hint.into(),
                repr: Repr::Ref,
                ty: TypeId::STRING,
            });
        }
        let seq = f.seqs.alloc(Seq {
            stmts: stmts.into_iter().map(|s| f.stmts.alloc(s)).collect(),
            term: Term::Return(Some(Operand::Var(v(2)))),
        });
        f.body = Some(seq);
        let id = m.add(f);
        (m, id)
    }

    #[test]
    fn detects_append_followed_by_drop_of_first_argument() {
        let (m, fid) = module_with(vec![
            append_stmt(v(2), v(0), Operand::Var(v(1))),
            Stmt::Drop(v(0)),
        ]);
        let analysis = OwnedAppends::analyze(&m);
        assert_eq!(analysis.paired_drop(fid, s(0)), Some(s(1)));
        assert!(analysis.contains(fid, s(0)));
    }

    #[test]
    fn rejects_non_adjacent_drop_self_append_and_reused_append() {
        let (m, fid) = module_with(vec![
            append_stmt(v(2), v(0), Operand::Const(Const::String("x".into()))),
            Stmt::Dup(v(1)),
            Stmt::Drop(v(0)),
        ]);
        assert!(!OwnedAppends::analyze(&m).contains(fid, s(0)));

        let (m, fid) = module_with(vec![
            append_stmt(v(2), v(0), Operand::Var(v(0))),
            Stmt::Drop(v(0)),
        ]);
        assert!(!OwnedAppends::analyze(&m).contains(fid, s(0)));

        let (m, fid) = module_with(vec![
            append_stmt(v(0), v(0), Operand::Var(v(1))),
            Stmt::Drop(v(0)),
        ]);
        assert!(!OwnedAppends::analyze(&m).contains(fid, s(0)));

        let (mut m, fid) = module_with(vec![
            append_stmt(v(2), v(0), Operand::Var(v(1))),
            Stmt::Drop(v(0)),
        ]);
        m.functions[fid].reuse.insert(s(0), v(0));
        assert!(!OwnedAppends::analyze(&m).contains(fid, s(0)));
    }
}
