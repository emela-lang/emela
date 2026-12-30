//! Cells stored in the records they are fields of (`emela_lir::opt::cell_fields`).
//!
//! The first tests lower a program with the scheduler written in Emela, which is the code that has
//! such records. The others build modules by hand, for the shapes that the pass has to leave alone.
//! What the programs print is checked on every target by the C corpus.

use crate::support;

use emela_core::{Builtin, CtorRef, EnumDef, EnumId, Roots, Type, TypeId, VariantDef};
use emela_core::{Module as CoreModule, monomorphize_from};
use emela_lir::opt::{LirRules, Options, run_mid_with};
use emela_lir::{
    Const, FnBuilder, Module, Operand, Stmt, Term, Value, VarId, convert_closures, dump, from_core,
    to_heap_with_options, verify,
};
use support::try_lower_with_opt;

/// A program that uses the scheduler and everything that tasks wait for.
const PROGRAM: &str = r#"
import Std.Generator.{Yield}
import Std.Queue.{Queue, QueueClosed}
import Std.Semaphore
import Std.Semaphore.{Semaphore}
import Std.Seq
import Std.Task.{Tasks}

fn numbers(out: use Yield[Int, ()]) -> () {
  out.yield(1)
  out.yield(2)
}

fn main() -> () fails QueueClosed {
  with q = Queue(capacity: 1), s = Semaphore(permits: 1), tasks = Tasks() {
    tasks.start(|| q.offer(1))
    dbg(Semaphore.with_permit(s, || q.take()))
    dbg(Seq.fold(|o| numbers(o), 0, |a: Int, b: Int| a + b))
    ()
  }
}
"#;

fn only(cell_fields: bool) -> Options {
    Options {
        rules: LirRules {
            cell_fields,
            ..LirRules::default()
        },
    }
}

/// The Heap IR of the program, verified, and the number of fields that the pass changed.
fn program(cell_fields: bool) -> (Module, u32) {
    let m = try_lower_with_opt(
        &[("main.emel", PROGRAM)],
        Roots::All,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        true,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let roots: Vec<_> = m
        .functions
        .iter()
        .filter(|(_, f)| f.name == "main")
        .map(|(id, _)| id)
        .collect();
    let (mono, _) = monomorphize_from(&m, &roots);
    let mut lir = from_core(mono).unwrap_or_else(|errors| panic!("{errors:?}"));
    let stats = to_heap_with_options(&mut lir, true, only(cell_fields));
    verify(&lir).unwrap_or_else(|errors| panic!("{errors:?}"));
    (lir, stats.cell_fields)
}

/// The fields of the type `name` that are cells, and those that hold the content of one.
fn cells(m: &Module, name: &str) -> (Vec<usize>, Vec<usize>) {
    let (_, def) = m
        .core
        .enums
        .iter()
        .find(|(_, def)| def.name.rsplit('.').next() == Some(name) && def.variants.len() == 1)
        .unwrap_or_else(|| panic!("no record {name}"));
    let variant = &def.variants[0];
    let boxed = (0..variant.tys.len())
        .filter(|&i| matches!(m.core.ty(variant.tys[i]), Type::Cell(_)))
        .collect();
    (boxed, variant.mutable.clone())
}

/// The cells of the records that a fiber, a wait and an object of a task are made of are stored in the
/// record. Using such a cell in another way (in a function value, or passed on) makes it an object
/// again, which this test is here to notice.
#[test]
fn the_records_of_the_scheduler_hold_their_cells() {
    let (plain, changed) = program(false);
    assert_eq!(changed, 0, "the flag turns the pass off");
    let (m, changed) = program(true);
    assert!(changed > 0);
    for name in [
        "Root",
        "Fibers",
        "Wait",
        "Waiter",
        "With",
        "Exhaustion",
        "Line",
    ] {
        let (before, _) = cells(&plain, name);
        let (left, stored) = cells(&m, name);
        assert!(!before.is_empty(), "{name} has no cell to store");
        assert_eq!(left, [0; 0], "{name} has a field that is a cell");
        assert_eq!(stored, before, "{name}");
    }
    // The code of the fiber writes its end, and must not hold the fiber that holds the code.
    let (left, stored) = cells(&m, "Fiber");
    assert_eq!(left.len(), 1, "only `end` stays a cell");
    assert!(stored.len() > 8);
}

/// A field that holds its content is never read as a field that does not change.
#[test]
fn a_stored_field_is_only_read_and_written_as_one() {
    let (m, _) = program(true);
    let mut writes = 0;
    for (_, f) in m.functions.iter() {
        for (_, stmt) in f.stmts.iter() {
            match stmt {
                Stmt::Let {
                    value: Value::Field { ctor, index, .. },
                    ..
                } => {
                    let variant = &m.core.enums[ctor.enum_id].variants[ctor.variant];
                    assert!(
                        !variant.mutable.contains(index),
                        "{}.{index} in {}",
                        variant.name,
                        f.name
                    );
                }
                Stmt::Let {
                    value:
                        Value::Builtin {
                            op: Builtin::FieldSet(_),
                            ..
                        },
                    ..
                } => writes += 1,
                _ => {}
            }
        }
    }
    assert!(writes > 0);
}

/// A module with `type R(id: Int, count: Cell[Int])`.
struct Record {
    core: CoreModule,
    ctor: CtorRef,
    ty: TypeId,
    cell: TypeId,
}

fn record() -> Record {
    record_with(|_| TypeId::INT)
}

/// The record with a cell of another content.
fn record_with(content: impl FnOnce(&mut CoreModule) -> TypeId) -> Record {
    let mut core = CoreModule::new();
    let content = content(&mut core);
    let cell = core.types.intern(Type::Cell(content));
    let enum_id: EnumId = core.add_enum(EnumDef {
        name: "R".to_owned(),
        params: 0,
        variants: vec![VariantDef::named(
            "R",
            vec![("id", TypeId::INT), ("count", cell)],
        )],
        error: false,
        external: false,
    });
    let ty = core.types.enum_type(enum_id, vec![]);
    Record {
        core,
        ctor: CtorRef {
            enum_id,
            variant: 0,
        },
        ty,
        cell,
    }
}

impl Record {
    fn new_cell(&self, b: &mut FnBuilder<'_>) -> VarId {
        b.assign(
            "c",
            self.cell,
            Value::Builtin {
                op: Builtin::CellNew,
                args: vec![Const::Int(0).into()],
            },
        )
    }

    fn make(&self, cell: VarId) -> Value {
        Value::Make {
            ctor: self.ctor,
            args: vec![Const::Int(7).into(), cell.into()],
        }
    }

    fn count(&self, b: &mut FnBuilder<'_>, base: VarId) -> VarId {
        b.assign(
            "count",
            self.cell,
            Value::Field {
                base,
                ctor: self.ctor,
                index: 1,
            },
        )
    }
}

fn read(b: &mut FnBuilder<'_>, cell: VarId) -> VarId {
    b.assign(
        "n",
        TypeId::INT,
        Value::Builtin {
            op: Builtin::CellGet,
            args: vec![cell.into()],
        },
    )
}

/// Runs the pass, and nothing else, on a module with the function that `build` makes. Returns the
/// number of fields and the dump.
fn run(r: Record, build: impl FnOnce(&Record, &mut FnBuilder<'_>)) -> (u32, String) {
    let mut b = FnBuilder::new(&r.core, "f");
    build(&r, &mut b);
    let f = b.finish();
    let mut m = Module::new(r.core);
    m.add(f);
    convert_closures(&mut m);
    let rules = LirRules {
        cell_fields: true,
        ..LirRules::none()
    };
    let stats = run_mid_with(&mut m, Options { rules });
    verify(&m).unwrap_or_else(|errors| panic!("{errors:?}"));
    // Nothing is left to do.
    let text = dump(&m);
    assert_eq!(run_mid_with(&mut m, Options { rules }).cell_fields, 0);
    assert_eq!(dump(&m), text);
    (stats.cell_fields, text)
}

#[test]
fn a_cell_of_a_record_becomes_the_field() {
    let (changed, text) = run(record(), |r, b| {
        let c = r.new_cell(b);
        let v = b.assign("r", r.ty, r.make(c));
        let c = r.count(b, v);
        let n = read(b, c);
        b.let_(
            None,
            Value::Builtin {
                op: Builtin::CellSet,
                args: vec![c.into(), n.into()],
            },
        );
        b.term(Term::Return(vec![]));
    });
    assert_eq!(changed, 1);
    assert!(!text.contains("$Cell"), "{text}");
    assert!(text.contains("$Field.get#1(r%"), "{text}");
    assert!(text.contains("$Field.set#1(r%"), "{text}");
}

/// Only the outer cell goes into the record, and the second run of `run` leaves the inner one, which
/// is the content of the field now.
#[test]
fn a_cell_in_the_cell_stays() {
    let mut inner = TypeId::INT;
    let r = record_with(|core| {
        inner = core.types.intern(Type::Cell(TypeId::INT));
        inner
    });
    let new = |arg: Operand| Value::Builtin {
        op: Builtin::CellNew,
        args: vec![arg],
    };
    let (changed, text) = run(r, |r, b| {
        let a = b.assign("a", inner, new(Const::Int(0).into()));
        let c = b.assign("c", r.cell, new(a.into()));
        let v = b.assign("r", r.ty, r.make(c));
        let outer = r.count(b, v);
        let held = b.assign(
            "held",
            inner,
            Value::Builtin {
                op: Builtin::CellGet,
                args: vec![outer.into()],
            },
        );
        read(b, held);
        b.term(Term::Return(vec![]));
    });
    assert_eq!(changed, 1);
    assert_eq!(text.matches("$Cell.new").count(), 1, "{text}");
    assert_eq!(text.matches("$Cell.get").count(), 1, "{text}");
}

/// The records that the loop makes share one cell.
#[test]
fn a_cell_made_in_front_of_a_loop_stays() {
    let (changed, text) = run(record(), |r, b| {
        let c = r.new_cell(b);
        let i = b.var("i", TypeId::INT);
        b.loop_(None, vec![(i, Const::Int(0).into())], |b| {
            let v = b.assign("r", r.ty, r.make(c));
            let count = r.count(b, v);
            let n = read(b, count);
            b.term(Term::Recur(vec![Operand::Var(n)]));
        });
        b.term(Term::Unreachable);
    });
    assert_eq!(changed, 0, "{text}");
    assert!(text.contains("$Cell.new"), "{text}");
}

#[test]
fn a_cell_that_two_records_share_stays() {
    let (changed, text) = run(record(), |r, b| {
        let c = r.new_cell(b);
        b.assign("a", r.ty, r.make(c));
        b.assign("b", r.ty, r.make(c));
        b.term(Term::Return(vec![]));
    });
    assert_eq!(changed, 0, "{text}");
}

/// One read that passes the cell on keeps the cells of the field, also where another function only
/// reads and writes them.
#[test]
fn a_cell_that_is_passed_on_stays() {
    let r = record();
    let cell = r.cell;
    let (changed, text) = run(r, |r, b| {
        b.set_ret(cell);
        let c = r.new_cell(b);
        let v = b.assign("r", r.ty, r.make(c));
        let first = r.count(b, v);
        read(b, first);
        let second = r.count(b, v);
        b.term(Term::Return(vec![second.into()]));
    });
    assert_eq!(changed, 0, "{text}");
}

/// The function value may be held by the record, which a reference to the record would keep alive.
#[test]
fn a_cell_that_a_function_value_captures_stays() {
    let mut r = record();
    let thunk = r.core.fn_type(Vec::new(), TypeId::INT);
    let (changed, text) = run(r, |r, b| {
        let c = r.new_cell(b);
        let v = b.assign("r", r.ty, r.make(c));
        let count = r.count(b, v);
        let f = b.var("f", thunk);
        b.closure(f, vec![], vec![count], false, |b| {
            let n = read(b, count);
            b.term(Term::Return(vec![n.into()]));
        });
        b.term(Term::Return(vec![]));
    });
    assert_eq!(changed, 0, "{text}");
}
