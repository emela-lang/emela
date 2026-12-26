//! Runs of statements that take an object apart (`emela_lir::analysis::unpack`).

use emela_core::{Module as CoreModule, TypeId};
use emela_lir::analysis::unpack::{Unpack, unpack};
use emela_lir::{Const, FnBuilder, Function, Stmt, StmtId, Value, VarId};

/// A function over a list of strings, built by `body`, with its statements and variables.
fn build(
    body: impl FnOnce(&mut FnBuilder<'_>, VarId, TypeId) -> Vec<VarId>,
) -> (Function, Vec<StmtId>, VarId, Vec<VarId>) {
    let mut core = CoreModule::default();
    let list = core.types.list(TypeId::STRING);
    let mut b = FnBuilder::new(&core, "f");
    let xs = b.param("xs", list);
    let vars = body(&mut b, xs, list);
    let f = b.finish();
    let stmts = f.seqs[f.body.expect("a body")].stmts.clone();
    (f, stmts, xs, vars)
}

#[test]
fn the_fields_of_a_cell_move() {
    let (f, stmts, xs, vars) = build(|b, xs, list| {
        let head = b.assign("head", TypeId::STRING, Value::ListHead(xs));
        b.stmt(Stmt::Dup(head));
        let tail = b.assign("tail", list, Value::ListTail(xs));
        b.stmt(Stmt::Dup(tail));
        b.stmt(Stmt::Drop(xs));
        b.stmt(Stmt::Drop(head));
        vec![head, tail]
    });
    assert_eq!(
        unpack(&f, &stmts),
        Some(Unpack {
            len: 5,
            base: xs,
            moved: vec![(0, vars[0]), (1, vars[1])],
        })
    );
}

/// What is not counted stays in the object, which releases it.
#[test]
fn a_field_that_is_only_read_does_not_move() {
    let (f, stmts, xs, vars) = build(|b, xs, list| {
        let head = b.assign("head", TypeId::STRING, Value::ListHead(xs));
        let tail = b.assign("tail", list, Value::ListTail(xs));
        b.stmt(Stmt::Dup(tail));
        b.stmt(Stmt::Drop(xs));
        vec![head, tail]
    });
    let run = unpack(&f, &stmts).expect("a run");
    assert_eq!((run.base, run.moved), (xs, vec![(1, vars[1])]));
}

#[test]
fn another_statement_ends_the_run() {
    let (f, stmts, ..) = build(|b, xs, _| {
        let head = b.assign("head", TypeId::STRING, Value::ListHead(xs));
        b.stmt(Stmt::Dup(head));
        b.assign("n", TypeId::INT, Value::Const(Const::Int(0)));
        b.stmt(Stmt::Drop(xs));
        vec![]
    });
    assert_eq!(unpack(&f, &stmts), None);
}

/// Two variables with the reference of one slot need two counts.
#[test]
fn a_slot_does_not_move_twice() {
    let (f, stmts, ..) = build(|b, xs, _| {
        for name in ["a", "b"] {
            let head = b.assign(name, TypeId::STRING, Value::ListHead(xs));
            b.stmt(Stmt::Dup(head));
        }
        b.stmt(Stmt::Drop(xs));
        vec![]
    });
    assert_eq!(unpack(&f, &stmts), None);
}

#[test]
fn the_object_must_be_given_up() {
    let (f, stmts, ..) = build(|b, xs, _| {
        let head = b.assign("head", TypeId::STRING, Value::ListHead(xs));
        b.stmt(Stmt::Dup(head));
        vec![]
    });
    assert_eq!(unpack(&f, &stmts), None);
}
