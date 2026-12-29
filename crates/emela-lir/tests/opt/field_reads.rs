//! Field-level ownership (`emela_lir::opt`, `field_reads`): the reads of a record move in front of
//! the first statement that consumes one of its fields, where nothing needs the record as a whole
//! afterwards.
//!
//! Each test lowers a program, runs the heap pipeline, and reads the dump of a function. The
//! verifier checks the balance of the references. What the programs print is checked on every
//! target by `owned_fields.emel` of the C corpus.

use crate::support;

use emela_core::{Roots, monomorphize_from};
use emela_lir::{dump_function, from_core, to_heap_with, verify};
use support::try_lower_with_opt;

const TYPES: &str = "\
import Std.Array.{Array}
import Std.Clock.{Clock}

type State(cells: Array[Int], names: List[String], steps: Int)
type Outer(state: State, tick: Int)
";

/// The Heap IR of the function `step` of the program, and how many reads the pass moved.
fn step(src: &str) -> (String, u32) {
    let src = format!("{TYPES}\n{src}");
    let m = try_lower_with_opt(
        &[("main.emel", &src)],
        Roots::All,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        false,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let roots: Vec<_> = m
        .functions
        .iter()
        .filter(|(_, f)| f.name == "step")
        .map(|(id, _)| id)
        .collect();
    let (mono, _) = monomorphize_from(&m, &roots);
    let mut lir = from_core(mono).unwrap_or_else(|errors| panic!("{errors:?}"));
    let stats = to_heap_with(&mut lir, true);
    verify(&lir).unwrap_or_else(|errors| panic!("{errors:?}"));
    let (_, f) = lir
        .functions
        .iter()
        .find(|(_, f)| f.name == "step")
        .expect("the function `step`");
    (dump_function(&lir, f), stats.field_reads)
}

/// Whether the text has the parts in this order.
fn in_order(text: &str, parts: &[&str]) -> bool {
    let mut rest = text;
    parts.iter().all(|part| match rest.split_once(part) {
        Some((_, after)) => {
            rest = after;
            true
        }
        None => false,
    })
}

#[test]
fn a_record_is_released_before_its_field_is_consumed() {
    let (text, moved) = step(
        "fn step(s: State, i: Int) -> State {
           State(cells: Array.set(s.cells, i, i), steps: s.steps + 1, ..s)
         }",
    );
    assert_eq!(moved, 2, "{text}");
    assert!(
        in_order(&text, &["drop s%0", "Array.set", "make"]),
        "{text}"
    );
}

#[test]
fn two_reads_of_an_inner_record_are_shared() {
    let (text, _) = step(
        "fn step(o: Outer, i: Int) -> Outer {
           Outer(state: State(cells: Array.set(o.state.cells, i, i), ..o.state), ..o)
         }",
    );
    assert_eq!(text.matches("Outer.Outer.state#0").count(), 1, "{text}");
    assert!(in_order(&text, &["drop o%0", "Array.set"]), "{text}");
    let set = text.find("Array.set").expect("the write");
    assert_eq!(text[..set].matches("drop ").count(), 2, "{text}");
}

#[test]
fn a_function_that_suspends_releases_the_record_too() {
    let (text, moved) = step(
        "fn step(s: State, i: Int) -> State uses { Clock } {
           clock <- Clock
           clock.sleep(1)
           State(cells: Array.set(s.cells, i, i), ..s)
         }",
    );
    assert_eq!(moved, 2, "{text}");
    assert!(
        in_order(&text, &["on_suspend", "drop s%0", "Array.set"]),
        "{text}"
    );
}

/// The arms consume the field and the reads come after them, so they move in front of the `if`.
#[test]
fn reads_after_a_branch_move_in_front_of_it() {
    let (text, _) = step(
        "fn step(s: State, i: Int) -> State {
           State(cells: if i > 0 { Array.set(s.cells, i, i) } else { s.cells }, ..s)
         }",
    );
    assert!(in_order(&text, &["drop s%0", "if ", "Array.set"]), "{text}");
}

#[test]
fn nothing_moves_where_it_would_not_release_the_record() {
    for (what, src) in [
        (
            "a use of the whole record comes later",
            "fn step(s: State, i: Int) -> (Array[Int], Int, State) {
               (Array.set(s.cells, i, i), s.steps, s)
             }",
        ),
        (
            "the arm that consumes the field does not reach the read",
            "fn step(s: State, i: Int) -> Array[Int] {
               if i > 0 { Array.set(s.cells, i, i) } else { Array.set(s.cells, s.steps, i) }
             }",
        ),
        (
            "the next turn of the loop needs the record",
            "fn step(s: State, i: Int) -> Int {
               if i > 0 {
                 a = Array.set(s.cells, i, i)
                 step(s, Array.size(a) + s.steps - i)
               } else {
                 i
               }
             }",
        ),
    ] {
        let (text, moved) = step(src);
        assert_eq!(moved, 0, "{what}:\n{text}");
    }
}

#[test]
fn a_record_that_may_hold_a_finalizer_keeps_its_reads() {
    let (text, moved) = step(
        "type Watched(cells: Array[Int], done: fn(Int) -> Int)

         fn step(s: Watched, i: Int) -> Watched {
           Watched(cells: Array.set(s.cells, i, i), ..s)
         }",
    );
    assert_eq!(moved, 0, "{text}");
}

#[test]
fn a_value_with_several_variants_keeps_its_reads() {
    let (text, moved) = step(
        "enum Shape {
           Filled(cells: Array[Int], steps: Int)
           Empty
         }

         fn step(s: Shape, i: Int) -> Shape {
           s match {
             Filled(cells:, steps: 0) -> Filled(cells: Array.set(cells, i, i), steps: 0)
             Filled(cells:, steps:) -> Filled(cells:, steps:)
             Empty -> Empty
           }
         }",
    );
    assert_eq!(moved, 0, "{text}");
}
