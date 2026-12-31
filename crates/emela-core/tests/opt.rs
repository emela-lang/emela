//! Tests for the Core IR optimisation pipeline (`emela_core::opt`).
//!
//! The passes themselves have their own tests next to them. These tests fix the properties of
//! the pipeline as a whole: the first run reaches the fixed point (a second run changes nothing),
//! the same source gives the same IR, `--no-opt` skips every pass, and the Option fusions fire
//! exactly where they should.

use crate::support;

use emela_core::opt::{CoreFn, CoreFns, Rules};
use emela_core::{dump, opt};
use support::{lower_files_with, lower_files_with_rules, lower_files_with_stats};

/// A program that each of the planned passes has something to do on (Option fusion, range
/// fusion, inlining), so that the idempotence test keeps its meaning once they are added.
const PROGRAM: &[(&str, &str)] = &[(
    "main.emel",
    "\
import Std.Array.{Array}

fn inc(x: Int) -> Int {
  x + 1
}

fn main() {
  xs = Array.from_list([1, 2, 3])
  dbg(Array.get(xs, 1) |> Option.or(0))
  dbg(Array.get(xs, 9) match {
    Some(x) -> x
    None -> -1
  })
  dbg(inc(List.fold(List.range(0, 3), 0, |acc, x| acc + x)))
  dbg(List.map(List.range(0, 3), |x| inc(x * 2)))
  dbg(Array.size(Array.from_list(List.map(List.range(0, 3), |x| inc(x)))))
}
",
)];

/// Programs whose fixed point the first sweep cannot reach: the fusion pattern is made by the
/// body of the callee, and only inlining that body into the caller puts the pattern where the
/// fusion looks. One sweep of the pipeline is not enough; the whole table has to run again.
///
/// The pattern cannot come from a call argument: inlining binds each argument to a fresh local
/// before the body runs, so `g(List.range(0, 3))` becomes `let xs = List.range(0, 3); …` and the
/// range fusion, which matches a direct `List.range` call, does not see it on any sweep.
const AFTER_INLINE: &[&[(&str, &str)]] = &[
    // `span()` is `List.range(0, 3)`, so `List.fold(span(), …)` becomes
    // `List.fold(List.range(0, 3), …)`, which the range fusion rewrites to a loop on the second
    // sweep.
    &[(
        "main.emel",
        "\
fn span() -> List[Int] {
  List.range(0, 3)
}

fn main() {
  dbg(List.fold(span(), 0, |a, b| a + b))
}
",
    )],
    // `first()` is `Array.get(Array.from_list([1]), 0)`, so `Option.or(first(), 0)` becomes
    // `Option.or(Array.get(…), 0)`, which the Option fusion rewrites to `ArrayGetOr` on the
    // second sweep.
    &[(
        "main.emel",
        "\
import Std.Array.{Array}

fn first() -> Option[Int] {
  Array.get(Array.from_list([1]), 0)
}

fn main() {
  dbg(Option.or(first(), 0))
}
",
    )],
];

/// Rebuilds the `core_fns` map that lowering passes to `run`, by IR name. `Lowered` does not
/// carry the map (it belongs to lowering), and the integration test cannot see lowering's own.
fn core_fns(m: &emela_core::Module) -> Vec<(emela_core::FnId, CoreFn)> {
    m.functions
        .iter()
        .filter_map(|(id, f)| {
            let name = f.name.split_once('$').map_or(f.name.as_str(), |(n, _)| n);
            let kind = match name {
                "Option.or" => CoreFn::OptionOr,
                "List.fold" => CoreFn::ListFold,
                "List.map" => CoreFn::ListMap,
                "List.range" => CoreFn::ListRange,
                "List.reverse" => CoreFn::ListReverse,
                _ if name.starts_with("List.") => CoreFn::Collection,
                _ => return None,
            };
            Some((id, kind))
        })
        .collect()
}

/// Lowers with the passes off, then runs the pipeline with `rules` and the implemented fusion laws.
///
/// A test that needs an earlier reduction to expose the shape the pass under test matches uses
/// this: lowering's `core_fns` map is not exposed, so it is rebuilt here for the fusions.
fn lower_and_run(
    files: &[(&str, &str)],
    rules: Rules,
) -> (emela_core::Module, emela_core::opt::Stats) {
    let mut m = lower_files_with(files, false);
    let mut ids: CoreFns = Default::default();
    for (id, kind) in core_fns(&m) {
        ids.insert(id, kind);
    }
    let stats = opt::run_with(
        &mut m,
        &ids,
        emela_core::opt::Options {
            rules,
            ..emela_core::opt::Options::default()
        },
    );
    (m, stats)
}

/// The first run reaches the fixed point: a second run changes nothing and leaves the IR as the
/// first run left it. A pass that is not idempotent must be fixed, not this test: the pipeline
/// repeats the whole table until a sweep changes nothing.
///
/// A program whose first sweep is enough reports `passes == 1`; the programs whose fusion pattern
/// only appears once inlining has run need a second sweep, so `passes == 2`. A run on a module
/// that is already at the fixed point changes nothing and reports `passes == 1`.
#[test]
fn a_second_run_is_a_no_op() {
    // The default pipeline (A10/PR-019) runs every reduction, so the first sweep has more to do
    // than it did when the new rules were off.
    let cases = [
        ("program", PROGRAM, 2),
        ("range after inline", AFTER_INLINE[0], 3),
        ("option after inline", AFTER_INLINE[1], 2),
    ];
    for (name, files, passes) in cases {
        // Lowered with the passes off, so the first `run` has all the work to do.
        let mut m = lower_files_with(files, false);
        let mut ids: CoreFns = Default::default();
        for (id, kind) in core_fns(&m) {
            ids.insert(id, kind);
        }
        let first = opt::run(&mut m, &ids, true);
        assert!(
            !first.is_empty(),
            "{name}: the first run changed nothing: {first:?}"
        );
        assert_eq!(first.passes, passes, "{name}: {first:?}");
        let once = dump(&m);
        let second = opt::run(&mut m, &ids, true);
        assert!(
            second.is_empty(),
            "{name}: a second run changed the IR: {second:?}"
        );
        assert_eq!(
            second.passes, 1,
            "{name}: a run at the fixed point takes one sweep: {second:?}"
        );
        assert_eq!(dump(&m), once, "{name}");
    }
}

/// The same source lowers to the same IR every time. A pass must not let hash iteration order or
/// fresh ID allocation decide anything.
#[test]
fn lowering_is_deterministic() {
    assert_eq!(
        dump(&lower_files_with(PROGRAM, true)),
        dump(&lower_files_with(PROGRAM, true))
    );
}

/// With the switch off (`--no-opt`) the passes do not run: the module is unchanged and `Stats` is
/// empty, whatever the passes would have done.
#[test]
fn optimize_false_changes_nothing() {
    let mut m = lower_files_with(PROGRAM, false);
    let mut ids: CoreFns = Default::default();
    for (id, kind) in core_fns(&m) {
        ids.insert(id, kind);
    }
    let before = dump(&m);
    let stats = opt::run(&mut m, &ids, false);
    assert!(stats.is_empty(), "{stats:?}");
    assert_eq!(dump(&m), before);
}

/// The fusions fire on the shapes they are for, and the dump shows the internal builtins and the
/// loop the range becomes.
#[test]
fn fusions_fire() {
    let (m, stats) = lower_files_with_stats(PROGRAM, true);
    assert_eq!(stats.option_or, 1);
    assert_eq!(stats.array_get_match, 1);
    assert_eq!(stats.range_fold, 1);
    assert_eq!(stats.range_map, 1);
    assert_eq!(stats.map_range, 1);
    let ir = dump(&m);
    assert!(ir.contains("@$Array.get_or"), "{ir}");
    assert!(ir.contains("@$Array.load_unchecked"), "{ir}");
    assert!(ir.contains("@$Array.map_range"), "{ir}");
    assert!(ir.contains("loop("), "{ir}");
}

/// A user's `fold`, `map` or `range` has the same name and shape as the core ones, but is a
/// different function: the fusion matches the identity lowering recorded, not the name.
#[test]
fn a_users_or_is_not_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn or(opt: Option[Int], default: Int) -> Int {
  opt match {
    Some(x) -> x
    None -> default
  }
}

fn main() {
  dbg(or(Array.get(Array.from_list([1, 2]), 0), 2))
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.option_or, 0, "{stats:?}");
}

/// The same for a user's `fold`, `map` and `range`.
#[test]
fn a_users_list_functions_are_not_fused() {
    let files = [(
        "main.emel",
        "\
fn range(from: Int, to: Int) -> List[Int] {
  if to <= from { [] } else { [to - 1, ..range(from, to - 1)] }
}

fn fold(xs: List[Int], from: Int, f: fn(Int, Int) -> Int) -> Int {
  xs match {
    [] -> from
    [x, ..rest] -> fold(rest, f(from, x), f)
  }
}

fn map(xs: List[Int], f: fn(Int) -> Int) -> List[Int] {
  xs match {
    [] -> []
    [x, ..rest] -> [f(x), ..map(rest, f)]
  }
}

fn main() {
  dbg(fold(range(0, 3), 0, |acc, x| acc + x))
  dbg(map(range(0, 3), |x| x * 2))
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.range_fold, 0, "{stats:?}");
    assert_eq!(stats.range_map, 0, "{stats:?}");
}

/// `()` and `Never` have no representation, so an `Array` of them is not fused (`ArrayGetOr`
/// would have to pass a value of no representation).
#[test]
fn unit_elements_are_not_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn main() {
  xs = Array.from_list([(), ()])
  dbg(Array.get(xs, 0) |> Option.or(()))
  dbg(Array.get(xs, 0) match {
    Some(_) -> 1
    None -> 0
  })
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.option_or, 0, "{stats:?}");
    assert_eq!(stats.array_get_match, 0, "{stats:?}");
}

/// The two shapes on `Bytes.get` become the internal `BytesGetOr`, and no `Bytes.get` is left.
#[test]
fn reads_of_a_byte_are_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Bytes.{Bytes}

fn total(b: Bytes, i: Int, acc: Int) -> Int {
  Bytes.get(b, i) match {
    Some(x) -> total(b, i + 1, acc + x)
    None -> acc
  }
}

fn any(b: Bytes, i: Int) -> Bool {
  Bytes.get(b, i) match {
    None -> False
    Some(_) -> True
  }
}

fn at(b: Bytes, i: Int) -> Int {
  Bytes.get(b, i) |> Option.or(0)
}

fn main() {
  b = Bytes.encode_utf8(\"ab\")
  dbg(total(b, 0, 0))
  dbg(any(b, 1))
  dbg(at(b, 2))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.bytes_get_match, 2, "{stats:?}");
    assert_eq!(stats.bytes_option_or, 1, "{stats:?}");
    let ir = dump(&m);
    assert!(ir.contains("@$Bytes.get_or(b%0, i%1, -1)"), "{ir}");
    assert!(ir.contains("@$Bytes.get_or(b%0, i%1, 0)"), "{ir}");
    assert!(!ir.contains("@Std.Bytes.get("), "{ir}");
}

/// A guard, a literal pattern and a user's `or` are not the shapes that the laws match, so they
/// keep the `Option`. So does a `match` that chooses between a function that may fail and one
/// that does not: the other order of the arms would give it another type. A read bound to a name
/// first is forwarded to its match and does fuse ([`a_let_bound_byte_read_is_forwarded_and_fused`]),
/// as does the inlined body of the user's `or` at a call whose argument is a direct read.
#[test]
fn other_reads_of_a_byte_are_not_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Bytes.{Bytes}

fn guarded(b: Bytes) -> Int {
  Bytes.get(b, 0) match {
    Some(x) where x > 1 -> x
    Some(_) -> 1
    None -> 0
  }
}

fn literal(b: Bytes) -> Int {
  Bytes.get(b, 0) match {
    Some(97) -> 1
    _ -> 0
  }
}

fn or(opt: Option[Int], default: Int) -> Int {
  opt match {
    Some(x) -> x
    None -> default
  }
}

error Bad

fn bad() -> Int fails Bad {
  fail Bad
}

fn good() -> Int {
  1
}

fn chosen(b: Bytes) -> Int fails Bad {
  f = Bytes.get(b, 0) match {
    Some(_) -> bad
    None -> good
  }
  f()
}

fn main() {
  b = Bytes.encode_utf8(\"ab\")
  dbg(guarded(b))
  dbg(literal(b))
  dbg(or(Bytes.get(b, 0), 2))
  dbg(chosen(b) escape { Bad -> 3 })
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    // The one fused read is the user's `or` inlined at its call with a direct `Bytes.get`
    // argument: δ binds the argument and forwarding moves the read into the inlined match,
    // which then has the shape `bytes_get_match` matches. The `Option.or` law does not fire.
    assert_eq!(stats.bytes_get_match, 1, "{stats:?}");
    assert_eq!(stats.bytes_option_or, 0, "{stats:?}");
    let ir = dump(&m);
    for name in ["guarded", "literal", "chosen"] {
        let segment = ir
            .split(&format!("fn {name}"))
            .nth(1)
            .unwrap_or_else(|| panic!("{name} is in the dump"));
        let segment = segment.split("\nfn ").next().unwrap();
        assert!(segment.contains("@Std.Bytes.get("), "{name}: {segment}");
        assert!(!segment.contains("@$Bytes.get_or"), "{name}: {segment}");
    }
}

/// `Array.from_list(List.map(List.range(lo, hi), f))` becomes the internal `ArrayMapRange`, whose
/// type arguments are the element type and the type of `f`. A boundary range (negative `lo`, and
/// `hi` not above `lo`) and an element type that is not `Int` are fused all the same.
#[test]
fn array_map_range_is_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn doubled(n: Int) -> Array[Int] {
  Array.from_list(List.map(List.range(0, n), |i| i * 2))
}

fn main() {
  dbg(Array.to_list(Array.from_list(List.map(List.range(-2, 2), |i| Int.to_string(i)))))
  dbg(Array.to_list(Array.from_list(List.map(List.range(3, 3), |i| i * 2))))
  dbg(Array.to_list(Array.from_list(List.map(List.range(5, 2), |i| i * 2))))
  dbg(Array.to_list(doubled(2)))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.map_range, 4, "{stats:?}");
    let ir = dump(&m);
    assert!(ir.contains("@$Array.map_range"), "{ir}");
}

/// The builtin has no failure edge and takes no evidence table, so an `f` that may fail or use an
/// effect is left to the list form, which keeps it.
#[test]
fn array_map_range_needs_a_pure_f() {
    let failing = [(
        "main.emel",
        "\
import Std.Array.{Array}

error Boom

fn failing(x: Int) -> Int fails Boom {
  x
}

fn main() {
  dbg(Array.size(Array.from_list(List.map(List.range(0, 3), failing))) escape { Boom -> 0 })
}
",
    )];
    let (_, stats) = lower_files_with_stats(&failing, true);
    assert_eq!(stats.map_range, 0, "{stats:?}");

    let effectful = [(
        "main.emel",
        "\
import Std.Array.{Array}

effect Log {
  fn log(msg: String) -> ()
}

handler Ignore: Log {
  fn log(msg) { () }
}

fn logging(x: Int) -> Int uses { Log } {
  log <- Log
  log.log(\"at #{x}\")
  x
}

fn main() {
  with Ignore {
    dbg(Array.size(Array.from_list(List.map(List.range(0, 3), logging))))
  }
}
",
    )];
    let (_, stats) = lower_files_with_stats(&effectful, true);
    assert_eq!(stats.map_range, 0, "{stats:?}");
}

/// `()` has no representation, so `Array[()]` has none either and the builtin (whose elements the
/// loop stores) is not made.
#[test]
fn array_map_range_of_unit_is_not_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn main() {
  dbg(Array.size(Array.from_list(List.map(List.range(0, 3), |i| ()))))
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.map_range, 0, "{stats:?}");
}

/// A user's `from_list` or `map` and a range bound to a `let` read twice are not the shape: the
/// fusion matches the bundled `Array.from_list` builtin and a direct `List.range` call, and a
/// binding is forwarded only to its single read.
#[test]
fn a_users_from_list_and_map_are_not_map_range() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn from_list(xs: List[Int]) -> List[Int] {
  xs
}

fn map(xs: List[Int], f: fn(Int) -> Int) -> List[Int] {
  xs
}

fn main() {
  dbg(from_list(map([1, 2], |x| x)))
  xs = List.range(0, 3)
  dbg(List.length(xs))
  dbg(Array.size(Array.from_list(List.map(xs, |x| x * 2))))
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.map_range, 0, "{stats:?}");
}

/// A producer bound to a `let` and read once, by the first evaluation after it, is forwarded to
/// that read, so the pipeline it starts is fused as if it were written nested.
#[test]
fn a_let_bound_range_read_once_is_forwarded_and_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn main() {
  xs = List.range(0, 3)
  ys = List.map(xs, |x| x * 2)
  dbg(Array.size(Array.from_list(ys)))
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 2, "{stats:?}");
    assert_eq!(stats.map_range, 1, "{stats:?}");
}

/// A binding whose read comes after an evaluation that may be observed (here a `dbg`) is not
/// forwarded: the producer would move past it.
#[test]
fn a_let_read_after_an_observable_evaluation_is_not_forwarded() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn main() {
  xs = List.range(0, 3)
  dbg(Array.size(Array.from_list(List.map(xs, |x| dbg(x)))))
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 1, "{stats:?}");
    let files = [(
        "main.emel",
        "\
fn main() {
  xs = List.range(0, 3)
  dbg(1)
  dbg(List.length(xs))
}
",
    )];
    let (_, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 0, "{stats:?}");
}

/// A read of an array bound to a `let` and taken apart by its first evaluation after the binding
/// is forwarded to that evaluation, so the `match` and the `Option.or` on it fuse as if the read
/// were written nested in them: no `Some` is made for either. The nested match's inner read is
/// written nested already and fuses in the same sweep.
#[test]
fn a_let_bound_array_read_is_forwarded_and_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn bound_match(a: Array[Int], i: Int) -> Int {
  t = Array.get(a, i)
  t match {
    Some(x) -> x
    None -> -1
  }
}

fn bound_or(a: Array[Int], i: Int, d: Int) -> Int {
  t = Array.get(a, i)
  Option.or(t, d)
}

fn nested(a: Array[Int], i: Int) -> Int {
  t = Array.get(a, i)
  t match {
    Some(x) -> Array.get(a, i + 1) match {
      Some(y) -> x + y
      None -> x
    }
    None -> -1
  }
}

fn main() {
  a = Array.from_list([10, 20, 30])
  dbg((bound_match(a, 1), bound_match(a, 3), bound_or(a, 3, -1), nested(a, 0)))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 3, "{stats:?}");
    assert_eq!(stats.array_get_match, 3, "{stats:?}");
    assert_eq!(stats.option_or, 1, "{stats:?}");
    let ir = dump(&m);
    assert!(ir.contains("@$Array.get_or"), "{ir}");
    assert!(ir.contains("@$Array.load_unchecked"), "{ir}");
    let bound = ir
        .split("fn bound_match")
        .nth(1)
        .expect("bound_match is in the dump");
    let bound = bound.split("\nfn ").next().unwrap();
    assert!(!bound.contains("@Std.Array.get["), "{bound}");
}

/// The same forwarding and fusion on a read of bytes, by a `match` and by an `Option.or`.
#[test]
fn a_let_bound_byte_read_is_forwarded_and_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Bytes.{Bytes}

fn bound_match(b: Bytes, i: Int) -> Int {
  t = Bytes.get(b, i)
  t match {
    Some(x) -> x
    None -> -1
  }
}

fn bound_or(b: Bytes, i: Int, d: Int) -> Int {
  t = Bytes.get(b, i)
  Option.or(t, d)
}

fn main() {
  b = Bytes.encode_utf8(\"ab\")
  dbg(bound_match(b, 1))
  dbg(bound_match(b, 2))
  dbg(bound_or(b, 2, -1))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 2, "{stats:?}");
    assert_eq!(stats.bytes_get_match, 1, "{stats:?}");
    assert_eq!(stats.bytes_option_or, 1, "{stats:?}");
    let ir = dump(&m);
    assert!(ir.contains("@$Bytes.get_or"), "{ir}");
    let bound = ir
        .split("fn bound_match")
        .nth(1)
        .expect("bound_match is in the dump");
    let bound = bound.split("\nfn ").next().unwrap();
    assert!(!bound.contains("@Std.Bytes.get("), "{bound}");
}

/// An index expression that prints is evaluated once, before the default, when a let-bound read
/// is forwarded into an `Option.or` and fused: the read is moved, not copied, and the fused
/// builtin's arguments keep their order.
#[test]
fn a_forwarded_read_keeps_an_effectful_index_before_the_default() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn bound_effect(a: Array[Int], i: Int) -> Int {
  t = Array.get(a, dbg(i))
  Option.or(t, dbg(9))
}

fn main() {
  dbg(bound_effect(Array.from_list([10, 20]), 1))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 1, "{stats:?}");
    assert_eq!(stats.option_or, 1, "{stats:?}");
    let ir = dump(&m);
    let bound = ir
        .split("fn bound_effect")
        .nth(1)
        .expect("bound_effect is in the dump");
    let bound = bound.split("\nfn ").next().unwrap();
    assert!(bound.contains("@$Array.get_or"), "{bound}");
    assert!(!bound.contains("@Std.Array.get["), "{bound}");
    assert_eq!(bound.matches("@dbg").count(), 2, "{bound}");
    let index = bound.find("dbg[Int](i").expect("the index dbg");
    let default = bound.find("dbg[Int](9").expect("the default dbg");
    assert!(index < default, "{bound}");
}

/// An index expression that may defect is evaluated before the bounds test and both arms when a
/// let-bound read is forwarded into its match and fused, as it was at the binding.
#[test]
fn a_forwarded_read_keeps_a_defective_index_before_the_test() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn bound_defect(a: Array[Int], d: Int) -> Int {
  t = Array.get(a, 1 / d)
  t match {
    Some(x) -> x
    None -> -1
  }
}

fn main() {
  dbg(bound_defect(Array.from_list([10]), 0))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 1, "{stats:?}");
    assert_eq!(stats.array_get_match, 1, "{stats:?}");
    let ir = dump(&m);
    let bound = ir
        .split("fn bound_defect")
        .nth(1)
        .expect("bound_defect is in the dump");
    let bound = bound.split("\nfn ").next().unwrap();
    assert!(!bound.contains("@Std.Array.get["), "{bound}");
    let defect = bound.find(" /[").expect("the division");
    let test = bound.find("if ").expect("the bounds test");
    let load = bound.find("load_unchecked").expect("the load");
    assert!(defect < test && test < load, "{bound}");
}

/// A let-bound read whose only read comes after an evaluation that may be observed is not
/// forwarded: the read, with its index, stays at the binding and the match keeps the `Option`.
#[test]
fn a_let_bound_read_after_an_observable_evaluation_is_not_forwarded() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn after_dbg(a: Array[Int], i: Int) -> Int {
  t = Array.get(a, i)
  dbg(0)
  t match {
    Some(x) -> x
    None -> -1
  }
}

fn main() {
  dbg(after_dbg(Array.from_list([10]), 0))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 0, "{stats:?}");
    assert_eq!(stats.array_get_match, 0, "{stats:?}");
    let ir = dump(&m);
    let after = ir
        .split("fn after_dbg")
        .nth(1)
        .expect("after_dbg is in the dump");
    let after = after.split("\nfn ").next().unwrap();
    assert!(after.contains("@Std.Array.get["), "{after}");
    assert!(!after.contains("load_unchecked"), "{after}");
}

/// A let-bound read read twice is not forwarded to either read: forwarding would evaluate the
/// read, and its index, twice. Both matches keep the one `Option` the binding made.
#[test]
fn a_let_bound_read_used_twice_is_not_forwarded() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn twice(a: Array[Int], i: Int) -> Int {
  t = Array.get(a, i)
  x = t match {
    Some(v) -> v
    None -> 0
  }
  y = t match {
    Some(v) -> v
    None -> 0
  }
  x + y
}

fn main() {
  dbg(twice(Array.from_list([10]), 0))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 0, "{stats:?}");
    assert_eq!(stats.array_get_match, 0, "{stats:?}");
    let ir = dump(&m);
    let twice = ir.split("fn twice").nth(1).expect("twice is in the dump");
    let twice = twice.split("\nfn ").next().unwrap();
    assert_eq!(twice.matches("@Std.Array.get[").count(), 1, "{twice}");
    assert!(!twice.contains("load_unchecked"), "{twice}");
}

/// A let-bound read read only on the right of `&&` is not forwarded into that operand: the right
/// operand runs only when the left holds, so the read and its index would run fewer times than
/// at the binding.
#[test]
fn a_let_bound_read_in_a_short_circuit_operand_is_not_forwarded() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn conditional(a: Array[Int], i: Int, flag: Bool) -> Bool {
  t = Array.get(a, dbg(i))
  flag && (t match {
    Some(_) -> True
    None -> False
  })
}

fn main() {
  dbg(conditional(Array.from_list([10]), 0, False))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 0, "{stats:?}");
    assert_eq!(stats.array_get_match, 0, "{stats:?}");
    let ir = dump(&m);
    let conditional = ir
        .split("fn conditional")
        .nth(1)
        .expect("conditional is in the dump");
    let conditional = conditional.split("\nfn ").next().unwrap();
    assert!(conditional.contains("@Std.Array.get["), "{conditional}");
    assert!(!conditional.contains("load_unchecked"), "{conditional}");
}

/// A let-bound read read only on the right of `||` is not forwarded into that operand: the right
/// operand runs only when the left does not hold, so the read and its index would run fewer times
/// than at the binding. The flag is `dbg(False)` so that δ copying the function into `main`
/// cannot decide the disjunction there and make the read unconditional in the copy.
#[test]
fn a_let_bound_read_in_a_disjunction_operand_is_not_forwarded() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn disjunction(a: Array[Int], i: Int, flag: Bool) -> Bool {
  t = Array.get(a, dbg(i))
  flag || (t match {
    Some(_) -> True
    None -> False
  })
}

fn main() {
  dbg(disjunction(Array.from_list([10]), 0, dbg(False)))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 0, "{stats:?}");
    assert_eq!(stats.array_get_match, 0, "{stats:?}");
    let ir = dump(&m);
    let disjunction = ir
        .split("fn disjunction")
        .nth(1)
        .expect("disjunction is in the dump");
    let disjunction = disjunction.split("\nfn ").next().unwrap();
    assert!(disjunction.contains("@Std.Array.get["), "{disjunction}");
    assert!(!disjunction.contains("load_unchecked"), "{disjunction}");
}

/// A let-bound byte read read only in a branch is not forwarded into that branch: the branch
/// runs only when its condition selects it, so the read and its index would run fewer times
/// than at the binding. The flag is `dbg(True)` so that δ copying the function into `main`
/// cannot select the branch there and make the read unconditional in the copy.
#[test]
fn a_let_bound_byte_read_in_a_branch_is_not_forwarded() {
    let files = [(
        "main.emel",
        "\
import Std.Bytes.{Bytes}

fn in_branch(b: Bytes, i: Int, flag: Bool) -> Int {
  t = Bytes.get(b, dbg(i))
  if flag {
    t match {
      Some(x) -> x
      None -> -1
    }
  } else {
    0
  }
}

fn main() {
  b = Bytes.encode_utf8(\"ab\")
  dbg(in_branch(b, 1, dbg(True)))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 0, "{stats:?}");
    assert_eq!(stats.bytes_get_match, 0, "{stats:?}");
    let ir = dump(&m);
    let in_branch = ir
        .split("fn in_branch")
        .nth(1)
        .expect("in_branch is in the dump");
    let in_branch = in_branch.split("\nfn ").next().unwrap();
    assert!(in_branch.contains("@Std.Bytes.get("), "{in_branch}");
    assert!(!in_branch.contains("get_or"), "{in_branch}");
}

/// A let-bound byte read read only inside a lambda is not forwarded into the lambda: the lambda
/// body does not run when it is made, so the read and its index would run at the call, not at
/// the binding (and the lambda here is called twice).
#[test]
fn a_let_bound_byte_read_in_a_lambda_is_not_forwarded() {
    let files = [(
        "main.emel",
        "\
import Std.Bytes.{Bytes}

fn in_lambda(b: Bytes, i: Int) -> Int {
  t = Bytes.get(b, dbg(i))
  f = |j| Option.or(t, j)
  f(1) + f(2)
}

fn main() {
  b = Bytes.encode_utf8(\"ab\")
  dbg(in_lambda(b, 1))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.forward, 0, "{stats:?}");
    assert_eq!(stats.bytes_option_or, 0, "{stats:?}");
    let ir = dump(&m);
    let in_lambda = ir
        .split("fn in_lambda")
        .nth(1)
        .expect("in_lambda is in the dump");
    let in_lambda = in_lambda.split("\nfn ").next().unwrap();
    assert!(in_lambda.contains("@Std.Bytes.get("), "{in_lambda}");
    assert!(!in_lambda.contains("get_or"), "{in_lambda}");
}

/// The passes run before monomorphisation, so the element type of a generic `Array[A]` is still
/// open when they see it: the instantiation may be `()`. The fused builtins produce the element,
/// so they need a representation (`ArrayGetOr` would carry a value without one, and
/// `ArrayLoadUnchecked` would have no destination in the Flow IR). Neither shape is fused in a
/// generic function, whatever it is instantiated with.
#[test]
fn a_generic_element_is_not_fused() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn or_default[A](a: Array[A], i: Int, d: A) -> A {
  Array.get(a, i) |> Option.or(d)
}

fn each[A](a: Array[A]) -> () {
  Array.get(a, 0) match {
    Some(x) -> { dbg(x)
      () }
    None -> ()
  }
}

fn main() {
  dbg(or_default(Array.from_list([(), ()]), 0, ()))
  each(Array.from_list([(), ()]))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.option_or, 0, "{stats:?}");
    assert_eq!(stats.array_get_match, 0, "{stats:?}");
    let ir = dump(&m);
    assert!(!ir.contains("@$Array.get_or"), "{ir}");
    assert!(!ir.contains("@$Array.load_unchecked"), "{ir}");
}

/// A lambda handed to a fused `List.fold`/`List.map` over a range is copied into the loop rather
/// than called through the closure it would be. The step is then straight-line code of the
/// enclosing function, which is what lets the backends inline and hoist the array reads in it, and
/// the closure (an allocation, plus a reference for each capture) is not made at all.
#[test]
fn a_range_loop_copies_in_its_lambda() {
    let files = [(
        "main.emel",
        "\
fn main() {
  dbg(List.fold(List.range(0, 3), 0, |acc, x| acc + x))
  dbg(List.map(List.range(0, 3), |x| x * 2))
}
",
    )];
    let (m, stats) = lower_files_with_stats(&files, true);
    assert_eq!(stats.range_fold, 1, "{stats:?}");
    assert_eq!(stats.range_map, 1, "{stats:?}");
    let ir = dump(&m);
    let main = ir
        .split("export fn main")
        .nth(1)
        .expect("main is in the dump");
    let main = main.split("\nfn ").next().unwrap();
    assert!(main.contains("loop("), "{main}");
    // The dump writes a lambda as `fn(x%0: Int) -> Int {` and an indirect call as `(f%1)(...)`.
    assert!(
        !main.contains("fn("),
        "the lambda was not copied in: {main}"
    );
    assert!(!main.contains("(f%"), "the call is still indirect: {main}");
}

/// The bounds test and the load of a fused `Array.get` whose array and index do not change in the
/// loop leave the loop: the test becomes one `if` around two copies of the loop, and the row is
/// loaded once instead of once per element. Nothing else about the loop's result changes.
#[test]
fn a_bounds_test_of_a_loop_leaves_it() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn get(m: Array[Array[Int]], i: Int, j: Int) -> Int {
  Array.get(m, i) match {
    Some(row) -> Array.get(row, j) |> Option.or(0)
    None -> 0
  }
}

fn dot(a: Array[Array[Int]], b: Array[Array[Int]], i: Int, j: Int, n: Int) -> Int {
  List.fold(List.range(0, n), from: 0, f: |acc, k| acc + get(a, i, k) * get(b, k, j))
}

fn main() {
  a = Array.from_list([Array.from_list([1, 2]), Array.from_list([3, 4])])
  dbg(dot(a, a, 0, 1, 2))
}
",
    )];
    // ζ removes the `let` copies inlining leaves in front of the work, and δ inlines `get` into
    // `dot`; the unswitch then sees the array and the index as parameters bound outside the loop.
    let (m, stats) = lower_and_run(
        &files,
        Rules {
            zeta: true,
            delta: true,
            ..Rules::none()
        },
    );
    assert!(stats.hoist > 0, "{stats:?}");
    let ir = dump(&m);
    let dot = ir.split("fn dot").nth(1).expect("dot is in the dump");
    let dot = dot.split("\nfn ").next().unwrap();
    // `k` is the loop's variable and `i` is fixed, so the test of the row of `a` runs once and
    // the loop is copied into its two arms. The row is loaded before the first loop; the second
    // get depends on `k` and keeps its test in the loop.
    let loop_at = dot.find("loop(").expect("dot has a loop");
    let head = &dot[..loop_at];
    assert!(
        head.contains("Array.size") && head.contains("load_unchecked"),
        "{dot}"
    );
    assert_eq!(dot.matches("loop(").count(), 2, "{dot}");
}

/// A copy of a name that a pattern binds is ζ reduction's business: `let y = x` is substituted
/// away when ζ is on, wherever the `let` is. The loop pass does not move it (see
/// [`a_loop_invariant_let_is_left_to_zeta`]), and ζ's substitution cannot use `x` before the
/// pattern binds it because the whole `let` is inside the same arm. A recursive function is
/// loopified, so its `match` arms are inside a loop.
#[test]
fn a_copy_of_a_pattern_binding_is_propagated() {
    let files = [(
        "main.emel",
        "\
fn sum(xs: List[Int], acc: Int) -> Int {
  xs match {
    [] -> acc
    [x, ..rest] -> {
      y = x
      sum(rest, acc + y)
    }
  }
}

fn main() {
  dbg(sum([1, 2, 3], 0))
}
",
    )];
    let (m, stats) = lower_files_with_rules(
        &files,
        Rules {
            zeta: true,
            ..Rules::none()
        },
    );
    assert!(stats.zeta > 0, "{stats:?}");
    let ir = dump(&m);
    let sum = ir.split("fn sum").nth(1).expect("sum is in the dump");
    assert!(sum.contains("loop("), "sum is loopified: {sum}");
    // `let y = x` is a copy of the pattern binding, and ζ removed it.
    assert!(!sum.contains("let y"), "{sum}");
}

/// The loop pass is unswitching only: a `let` whose value is a name bound outside the loop stays
/// where it is, and ζ is the rule that propagates it. The A9/PR-018 split removed the let half of
/// the old `hoist`; this test pins that the loop pass does not take it back.
#[test]
fn a_loop_invariant_let_is_left_to_zeta() {
    let files = [(
        "main.emel",
        "\
fn sum(xs: List[Int], acc: Int, base: Int) -> Int {
  xs match {
    [] -> acc
    [x, ..rest] -> {
      z = base
      y = x + z
      sum(rest, acc + y, base)
    }
  }
}

fn main() {
  dbg(sum([1, 2, 3], 0, 10))
}
",
    )];
    // Every reduction rule off: only the ungated loop pass and δ run.
    let (m, stats) = lower_files_with_rules(&files, Rules::none());
    assert_eq!(stats.hoist, 0, "{stats:?}");
    let ir = dump(&m);
    let sum = ir.split("fn sum").nth(1).expect("sum is in the dump");
    let loop_at = sum.find("loop(").expect("sum is loopified");
    // `let z = base` reads a parameter bound outside the loop, but no let is hoisted any more.
    assert!(sum[loop_at..].contains("let z"), "{sum}");
}

/// The same hoist for an array whose elements are records: a fixed position (`Array.get(a, 0)`
/// or a variable bound outside the loop) is tested and loaded once, and the loop's body reads
/// the name it bound. The element representation is the backend's business, so the pass is the
/// same word arrays and by-value arrays.
#[test]
fn a_fixed_record_read_leaves_the_loop() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

type Point(x: Int, y: Int)

fn sum(points: Array[Point], n: Int) -> Int {
  List.fold(List.range(0, n), from: 0, f: |acc, k| {
    p = Array.get(points, 0) match {
      Some(p) -> p
      None -> Point(x: 0, y: 0)
    }
    q = Array.get(points, k) match {
      Some(q) -> q
      None -> Point(x: 0, y: 0)
    }
    acc + p.x + p.y + q.x + q.y
  })
}

fn main() {
  dbg(sum(Array.from_list([Point(x: 1, y: 2), Point(x: 3, y: 4)]), 2))
}
",
    )];
    // As above, ζ is what exposes the invariant array and index to the unswitch; the let half of
    // the old hoist did it before A9/PR-018.
    let (m, stats) = lower_and_run(
        &files,
        Rules {
            zeta: true,
            ..Rules::none()
        },
    );
    assert!(stats.hoist > 0, "{stats:?}");
    let ir = dump(&m);
    let sum = ir.split("fn sum").nth(1).expect("sum is in the dump");
    let sum = sum.split("\nfn ").next().unwrap();
    // The index is the literal 0, so the test is `(0 >= 0)`; it and its load are before the first
    // loop, and the loop keeps the test of the position that changes with `k`.
    let loop_at = sum.find("loop(").expect("sum has a loop");
    let head = &sum[..loop_at];
    assert!(
        head.contains("Array.size[Point]") && head.contains("load_unchecked[Point]"),
        "{sum}"
    );
    assert_eq!(sum.matches("loop(").count(), 2, "{sum}");
}

/// A program with `k` loop-invariant `Array.get` bounds tests in one loop body (issue #858).
fn many_invariant_gets(k: usize) -> String {
    let params: Vec<String> = (0..k).map(|i| format!("j{i}: Int")).collect();
    let mut body = String::new();
    let mut sum = String::from("acc");
    for i in 0..k {
        body.push_str(&format!(
            "    x{i} = Array.get(a, j{i}) match {{\n      Some(v) -> v\n      None -> {i}\n    }}\n"
        ));
        sum.push_str(&format!(" + x{i}"));
    }
    let args: Vec<String> = (0..k)
        .map(|i| {
            if i % 2 == 0 {
                i.to_string()
            } else {
                "-1".to_owned()
            }
        })
        .collect();
    format!(
        "\
import Std.Array.{{Array}}

fn many(a: Array[Int], {}, n: Int) -> Int {{
  List.fold(List.range(0, n), 0, |acc, _| {{
{}    {}
  }})
}}

fn main() {{
  a = Array.from_list([1, 2, 3])
  dbg(many(a, {}, 3))
  ()
}}
",
        params.join(", "),
        body,
        sum,
        args.join(", ")
    )
}

/// Issue #858: with `k` loop-invariant bounds tests, the unswitch used to remove one test per
/// sweep and copy the loop for each, so the sweep created `2^k` loops and needed `k + 1` sweeps.
/// At `k = 6, 7, 8` the debug compiler hit the `MAX_PASSES` convergence assert, and the release
/// compiler stopped after 8 sweeps with an output that had doubled for every test.
///
/// The pass now spends an absolute per-function copy budget and processes the loops an unswitch
/// creates in the same call, so it reaches its own fixed point without one sweep per test. The
/// run converges, the dump stays bounded, and a second run changes nothing.
///
/// ζ is on because `array_get_match` binds the array and the index in `let`s inside the loop body;
/// ζ is what removes those copies so that the unswitch can see the names as bound outside the
/// loop. That is the same reason [`a_bounds_test_of_a_loop_leaves_it`] and
/// [`a_fixed_record_read_leaves_the_loop`] run ζ. Every other reduction stays off; the unswitch
/// has no flag and runs in either case.
#[test]
fn many_invariant_bounds_tests_stay_within_the_copy_budget() {
    for k in [6usize, 7, 8] {
        let source = many_invariant_gets(k);
        let files = [("main.emel", source.as_str())];
        let mut m = lower_files_with(&files, false);
        let mut ids: CoreFns = Default::default();
        for (id, kind) in core_fns(&m) {
            ids.insert(id, kind);
        }
        let options = emela_core::opt::Options {
            rules: Rules {
                zeta: true,
                ..Rules::none()
            },
            ..emela_core::opt::Options::default()
        };
        let first = opt::run_with(&mut m, &ids, options);
        assert!(first.hoist > 0, "k={k}: nothing was unswitched: {first:?}");
        assert!(
            first.passes < 8,
            "k={k}: the pipeline did not converge quickly: {first:?}"
        );
        assert!(
            emela_core::verify(&m).is_ok(),
            "k={k}: the unswitched IR does not verify"
        );
        let once = dump(&m);
        let loops = once.matches("loop(").count();
        // `2^8` would be 256 copies; the absolute copy budget stops at a small multiple of the
        // loops the program already had.
        assert!(loops <= 32, "k={k}: {loops} loops in the dump: {once}");
        assert!(
            once.lines().count() < 2000,
            "k={k}: the dump grew to {} lines",
            once.lines().count()
        );
        let second = opt::run_with(&mut m, &ids, options);
        assert!(
            second.is_empty(),
            "k={k}: a second run changed the IR again: {second:?}"
        );
        assert_eq!(
            second.passes, 1,
            "k={k}: a run at the fixed point takes one sweep: {second:?}"
        );
        assert_eq!(dump(&m), once, "k={k}: the second run changed the dump");
    }
}

/// A parameter that every self tail call passes back unchanged is not a loop variable after the
/// pipeline: the array of a binary search is read as the parameter, while the bounds the calls
/// change stay loop variables (`loop.invariant_var`).
#[test]
fn an_invariant_parameter_is_not_a_loop_variable() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn search(xs: Array[Int], key: Int, lo: Int, hi: Int) -> Int {
  if lo >= hi {
    lo
  } else {
    mid = (lo + hi) / 2
    if (Array.get(xs, mid) |> Option.or(0)) < key {
      search(xs, key, mid + 1, hi)
    } else {
      search(xs, key, lo, mid)
    }
  }
}

fn main() {
  dbg(search(Array.from_list([1, 3, 5, 7]), 5, 0, 4))
}
",
    )];
    let (m, stats) = lower_and_run(&files, Rules::none());
    assert_eq!(stats.invariant_vars, 2, "{stats:?}");
    let ir = dump(&m);
    let search = ir.split("fn search").nth(1).expect("search is in the dump");
    let search = search.split("\nfn ").next().unwrap();
    let header = search
        .lines()
        .find(|l| l.trim_start().starts_with("loop("))
        .expect("search is loopified");
    // `lo` and `hi` are changed by one of the two calls each, so they stay; `xs` and `key` are
    // passed back unchanged by both and are read as the parameters.
    assert!(
        header.contains("= lo%") && header.contains("= hi%"),
        "{search}"
    );
    assert!(
        !header.contains("xs") && !header.contains("key"),
        "{search}"
    );
    assert!(search.contains("(xs%0, mid"), "{search}");
    assert!(
        search
            .lines()
            .filter(|l| l.contains("recur("))
            .all(|l| l.matches(", ").count() == 1),
        "every recur passes the two loop variables only: {search}"
    );
}

/// [dyn.order] The sole read is in the second argument. A scalar division before it is
/// inert only with a known nonzero divisor. Moving the map past a defect loses its output.
#[test]
fn forwarding_stops_at_a_possible_integer_defect() {
    for (first, forwarded) in [("n / 2", 1), ("n / n", 0), ("n % n", 0)] {
        let src = format!(
            "fn test(n: Int) -> (Int, List[Int]) {{
  xs = List.map([1, 2], |i| dbg(i))
  ({first}, xs)
}}
fn main() {{ dbg(test(0)) }}"
        );
        let (_, stats) = lower_files_with_stats(&[("main.emel", &src)], true);
        assert_eq!(stats.forward, forwarded, "{first}: {stats:?}");
    }
}
