//! Tests of the cells that are stored in their records (`emela_core::opt::cell_fields`), on the
//! runtime written in Emela: it is the only code that may name a cell.

use crate::support;

use emela_core::{Builtin, Expr, Module, Type};
use support::lower_files_mono_with_stats;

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

fn lower(optimize: bool) -> (Module, u32) {
    let (m, stats) = lower_files_mono_with_stats(&[("main.emel", PROGRAM)], "js", optimize);
    (m, stats.cell_fields)
}

/// The fields of the type `name` that are cells, and those that hold the content of one.
fn cells(m: &Module, name: &str) -> (usize, usize) {
    let def = m
        .enums
        .iter()
        .map(|(_, def)| def)
        .find(|def| def.name.rsplit('.').next() == Some(name))
        .unwrap_or_else(|| panic!("no type {name}"));
    let tys = &def.variants[0].tys;
    let boxed = tys.iter().filter(|&&t| matches!(m.ty(t), Type::Cell(_)));
    (boxed.count(), def.variants[0].mutable.len())
}

/// Every cell of the records that a fiber, a wait and an object of a task are made of is stored in
/// the record. A use of such a cell in another way (in a lambda, or passed on) makes it an object
/// again, which this test is here to notice.
#[test]
fn the_records_of_the_runtime_hold_their_cells() {
    let (plain, changed) = lower(false);
    assert_eq!(changed, 0, "nothing changes without the optimisations");
    let (m, changed) = lower(true);
    assert!(changed > 0);
    for name in [
        "Launch",
        "Root",
        "Roll",
        "Batch",
        "Fiber",
        "Wait",
        "Waiter",
        "With",
        "Scope",
        "Owner",
        "Line",
        "Waits",
        "Waiting",
        "Queue",
        "Semaphore",
        "Yields",
        "Generator",
    ] {
        let (before, _) = cells(&plain, name);
        let (left, stored) = cells(&m, name);
        assert_eq!(left, 0, "{name} has a field that is a cell");
        if name != "Queue" && name != "Semaphore" {
            assert!(stored > 0, "{name} stores no cell");
        }
        assert_eq!(stored, before, "{name}");
    }
}

/// A stored field is written with `FieldSet` and never read as an immutable field.
#[test]
fn a_stored_field_is_only_used_as_one() {
    fn check(m: &Module, e: &Expr, sets: &mut usize) {
        match e {
            Expr::Field { ctor, index, .. } => {
                let def = &m.enums[ctor.enum_id].variants[ctor.variant];
                assert!(!def.mutable.contains(index), "{}.{index}", def.name);
            }
            Expr::Builtin {
                op: Builtin::FieldSet(_),
                ..
            } => *sets += 1,
            _ => {}
        }
        e.for_each_child(&mut |c| check(m, c, sets));
    }
    let (m, _) = lower(true);
    let mut sets = 0;
    for (_, f) in m.functions.iter() {
        check(&m, &f.body, &mut sets);
    }
    assert!(sets > 0);
}
