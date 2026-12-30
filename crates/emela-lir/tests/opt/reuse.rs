//! Perceus reuse (`emela_lir::opt::reuse` and the deferral of `dup`s before it): what a `match`
//! binds is moved out of a value held once, and a constructor of the same size writes into its
//! cell.
//!
//! Each test lowers a program, runs the heap pipeline, and reads the dump of a function. The
//! verifier checks the balance of the references and of the cells on every path. The backend half
//! is in `crates/emela-driver/tests/opt/reuse.rs`.

use crate::support;

use emela_core::{Roots, monomorphize_from};
use emela_lir::opt::{LirRules, Options, Stats, reuse};
use emela_lir::{
    DropKind, Function, Module, dump_function, from_core, to_heap_with_options, verify,
};
use support::try_lower_with_opt;

/// The Heap IR of the program, verified, with the counters of the passes.
fn heap(src: &str, reuse: bool) -> (Module, Stats) {
    let m = try_lower_with_opt(
        &[("main.emel", src)],
        Roots::Exported,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        false,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let roots: Vec<_> = m
        .functions
        .iter()
        .filter(|(_, f)| f.exported)
        .map(|(id, _)| id)
        .collect();
    let (mono, _) = monomorphize_from(&m, &roots);
    let mut lir = from_core(mono).unwrap_or_else(|errors| {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("conversion errors:\n{}", lines.join("\n"));
    });
    let rules = LirRules {
        reuse,
        ..LirRules::default()
    };
    let stats = to_heap_with_options(&mut lir, true, Options { rules });
    verified(&lir);
    (lir, stats)
}

fn verified(m: &Module) {
    if let Err(errors) = verify(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("{}\n{}", lines.join("\n"), emela_lir::dump(m));
    }
}

/// The function of the program with the name, and its dump.
fn function<'a>(m: &'a Module, name: &str) -> (&'a Function, String) {
    let (_, f) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == name)
        .unwrap_or_else(|| panic!("no function {name}"));
    (f, dump_function(m, f))
}

/// How many `let`s of the function write into a cell.
fn reused(f: &Function) -> usize {
    f.reuse.len()
}

/// How many `drop`s give back a cell that nothing was written into.
fn given_back(f: &Function) -> usize {
    f.drop_kinds
        .values()
        .filter(|k| matches!(k, DropKind::Cell(_)))
        .count()
}

/// `match` moves the string and the tail out, and the new cell is the old one: no `dup` is left.
#[test]
fn a_rebuilt_list_cell_is_written_again() {
    let (m, stats) = heap(
        "\
fn mark(xs: List[String], n: Int) -> List[String] {
  xs match {
    [] -> []
    [x, ..rest] -> [\"#{x}!\", ..mark(rest, n + 1)]
  }
}

fn main() {
  dbg(mark([\"a\", \"b\"], 0))
}
",
        true,
    );
    let (f, text) = function(&m, "mark");
    assert_eq!(reused(f), 1, "{text}");
    assert_eq!(f.unpacks.len(), 1, "{text}");
    assert!(!text.contains("dup"), "{text}");
    assert!(text.contains(" keeps cell"), "{text}");
    assert!(text.contains(" in cell"), "{text}");
    assert!(!f.borrowed.contains(&true), "xs stays owned:\n{text}");
    assert!(stats.reuse >= 1 && stats.unpacked >= 1, "{stats:?}");
}

const TREE: &str = "\
enum Tree {
  Leaf
  Node(left: Tree, key: Int, right: Tree)
}

fn insert(t: Tree, k: Int) -> Tree {
  t match {
    Leaf -> Node(left: Leaf, key: k, right: Leaf)
    Node(left:, key:, right:) -> if k < key {
      Node(left: insert(left, k), key: key, right: right)
    } else {
      Node(left: left, key: key, right: insert(right, k))
    }
  }
}

fn sum(t: Tree) -> Int {
  t match {
    Leaf -> 0
    Node(left:, key:, right:) -> sum(left) + key + sum(right)
  }
}

fn main() {
  dbg(sum(insert(insert(Leaf, 2), 1)))
}
";

/// The cell is held across the recursive call, on both arms.
#[test]
fn a_path_copy_reuses_the_path() {
    let (m, _) = heap(TREE, true);
    let (f, text) = function(&m, "insert");
    assert_eq!(reused(f), 2, "{text}");
    assert!(!text.contains("dup"), "{text}");
}

/// A function that only reads its parameter still borrows it.
#[test]
fn a_parameter_that_is_only_read_stays_borrowed() {
    let (m, _) = heap(TREE, true);
    let (f, text) = function(&m, "sum");
    assert_eq!(f.borrowed, [true], "{text}");
    assert!(f.unpacks.is_empty() && f.reuse.is_empty(), "{text}");
}

/// The arm without a constructor gives the cell back; the other writes into it.
#[test]
fn an_arm_that_makes_nothing_gives_the_cell_back() {
    let (m, _) = heap(
        "\
fn keep(xs: List[String], n: Int) -> List[String] {
  xs match {
    [] -> []
    [x, ..rest] -> if n < String.byte_size(x) {
      [x, ..rest]
    } else {
      rest
    }
  }
}

fn main() {
  dbg(keep([\"a\", \"b\"], 0))
}
",
        true,
    );
    let (f, text) = function(&m, "keep");
    assert_eq!(reused(f), 1, "{text}");
    assert_eq!(given_back(f), 1, "{text}");
}

/// A call that may end with a defect has a landing, which gives the cell back.
#[test]
fn a_landing_gives_the_cell_back() {
    let (m, _) = heap(
        "\
fn check(n: Int) -> Int {
  if n < 0 {
    panic(\"negative\")
  } else {
    n / (n - 7)
  }
}

fn all(xs: List[Int]) -> List[Int] {
  xs match {
    [] -> []
    [x, ..rest] -> {
      y = check(x)
      [y, ..all(rest)]
    }
  }
}

fn main() {
  dbg(all([1, 2]))
}
",
        true,
    );
    let (f, text) = function(&m, "all");
    assert_eq!(reused(f), 1, "{text}");
    assert!(given_back(f) >= 1, "{text}");
}

/// A second run finds nothing to do, and the flag off leaves no trace.
#[test]
fn the_pass_is_idempotent_and_optional() {
    let (mut m, _) = heap(TREE, true);
    let before = emela_lir::dump(&m);
    let again = reuse::run(&mut m);
    assert_eq!((again.reuse, again.unpacked), (0, 0));
    assert_eq!(emela_lir::dump(&m), before);

    let (off, stats) = heap(TREE, false);
    assert_eq!((stats.reuse, stats.unpacked, stats.rc_deferred), (0, 0, 0));
    assert!(
        off.functions
            .iter()
            .all(|(_, f)| f.reuse.is_empty() && f.unpacks.is_empty())
    );
}

/// [dyn.suspend] The tail is live across a suspending operation. Even if the chosen
/// handler returns immediately, this function's frame cannot save a cell for reuse.
#[test]
fn a_rebuilt_list_cell_is_not_held_across_a_suspension() {
    let (m, _) = heap(
        r##"
effect Mark {
  suspend fn mark(s: String) -> String
}

handler Bang: Mark {
  fn mark(s) { "#{s}!" }
}

fn rewrite(xs: List[String]) -> List[String] uses { Mark } {
  m <- Mark
  xs match {
    [] -> []
    [x, ..rest] -> [m.mark(x), ..rewrite(rest)]
  }
}

fn main() {
  with Bang { dbg(rewrite(["a", "b"])) }
}
"##,
        true,
    );
    let (f, text) = function(&m, "rewrite");
    assert!(f.suspends, "{text}");
    assert!(f.unpacks.is_empty() && f.reuse.is_empty(), "{text}");
}
