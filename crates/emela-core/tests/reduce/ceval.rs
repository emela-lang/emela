//! Tests for compile-time evaluation on the monomorphic Core IR (`emela_core::opt::ceval`).
//!
//! A closed pure expression is replaced by its value; anything the interpreter must not or cannot
//! decide (an effect, a defect, an unbounded loop) stays as it was, so the program behaves the same.

use crate::support;

use emela_core::opt::ceval::FUEL;
use emela_core::{Callee, Expr, Lit, Module, dump};
use support::lower_files_mono_with_stats;

/// The body of the function named `name`.
fn body<'m>(m: &'m Module, name: &str) -> &'m Expr {
    let (_, f) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == name)
        .unwrap_or_else(|| panic!("no function `{name}`"));
    &f.body
}

/// Whether `e` contains the literal `lit`.
fn has_lit(e: &Expr, lit: &Lit) -> bool {
    if matches!(e, Expr::Lit(l) if l == lit) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= has_lit(c, lit));
    found
}

/// The number of nodes of `e` that satisfy `pred`.
fn count(e: &Expr, pred: &dyn Fn(&Expr) -> bool) -> usize {
    let mut n = usize::from(pred(e));
    e.for_each_child(&mut |c| n += count(c, pred));
    n
}

/// Whether `e` calls anything.
fn has_call(e: &Expr) -> bool {
    if matches!(e, Expr::Call { .. }) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= has_call(c));
    found
}

/// A naive Fibonacci of a literal is its value: the interpreter remembers the calls, so the
/// exponential recursion costs the number of distinct calls.
#[test]
fn a_call_with_literal_arguments_becomes_its_value() {
    let files = [(
        "main.emel",
        "\
fn fib(n: Int) -> Int {
  if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() {
  dbg(fib(40))
  ()
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.ceval >= 1, "{stats:?}");
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(102_334_155)), "{}", dump(&m));
    assert!(!has_call(main), "{}", dump(&m));
}

/// Wrapping arithmetic, strings, records and lists are evaluated with the targets' semantics, and
/// a binding whose value is known and no longer read disappears.
#[test]
fn data_and_wrapping_arithmetic_are_evaluated_as_the_targets_do() {
    let files = [(
        "main.emel",
        "\
type Pt(x: Int, y: Int)

fn step(p: Pt) -> Pt {
  Pt(x: p.x * 65599 + p.y, y: p.x - 1)
}

fn go(p: Pt, i: Int) -> Pt {
  if i == 0 { p } else { go(step(p), i - 1) }
}

fn main() {
  p = go(Pt(x: 1, y: 2), 100)
  dbg(\"#{p.x} #{p.y}\")
  dbg(List.map([1, 2, 3], |x| x * 2))
  ()
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.ceval >= 2, "{stats:?}");
    let main = body(&m, "main");
    assert!(!has_call(main), "{}", dump(&m));
}

/// A division by zero is a defect at run time; the interpreter stops and the expression stays, so
/// the program still raises it.
#[test]
fn an_expression_that_raises_a_defect_stays() {
    let files = [(
        "main.emel",
        "\
fn half(n: Int, d: Int) -> Int {
  n / d
}

fn main() {
  dbg(half(10, 0))
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let divisions = |m: &Module| {
        m.functions
            .iter()
            .map(|(_, f)| {
                count(&f.body, &|e| {
                    matches!(
                        e,
                        Expr::Binary {
                            op: emela_core::BinOp::Div,
                            ..
                        }
                    )
                })
            })
            .sum::<usize>()
    };
    assert_eq!(divisions(&m), 1, "{}", dump(&m));
}

/// Output is an effect: `dbg` inside the evaluated function stops the interpreter.
#[test]
fn an_expression_with_output_stays() {
    let files = [(
        "main.emel",
        "\
fn noisy(n: Int) -> Int {
  dbg(n)
  n + 1
}

fn main() {
  dbg(noisy(1))
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let dbgs: usize = m
        .functions
        .iter()
        .map(|(_, f)| {
            count(&f.body, &|e| {
                matches!(
                    e,
                    Expr::Builtin {
                        op: emela_core::Builtin::Dbg,
                        ..
                    }
                )
            })
        })
        .sum();
    assert_eq!(dbgs, 2, "{}", dump(&m));
}

/// A loop that does not end within the fuel stays a loop.
#[test]
fn a_loop_over_the_fuel_stays() {
    let files = [(
        "main.emel",
        "\
fn spin(i: Int) -> Int {
  if i == 0 - 1 { i } else { spin(i + 1) }
}

fn main() {
  dbg(spin(0))
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    assert!(has_call(body(&m, "main")), "{}", dump(&m));
}

/// The fuel is only for what can have a value. Each part of `main` around `count` prints or takes the
/// result of something that does, and evaluating one of them would evaluate `count` first: this
/// `count` takes more than half of the fuel, so there would not be enough for it again.
#[test]
fn an_expression_that_has_no_value_takes_no_fuel() {
    let n = FUEL / 14;
    let source = format!(
        "\
fn count(i: Int, n: Int) -> Int {{
  if i == n {{ i }} else {{ count(i + 1, n) }}
}}

fn show(n: Int) -> Int {{
  if n > 9 {{ dbg(n) }} else {{ show(n + 1) }}
}}

fn main() {{
  dbg(show(count(0, {n})) + 1)
  ()
}}
"
    );
    let files = [("main.emel", source.as_str())];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let main = body(&m, "main");
    let looped = count(main, &|e| matches!(e, Expr::Loop { .. }));
    let called = count(main, &|e| match e {
        Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } => m.functions[*f].name == "count",
        _ => false,
    });
    assert_eq!((looped, called), (0, 0), "{}", dump(&m));
    assert!(has_lit(main, &Lit::Int(n as i32)), "{}", dump(&m));
}

/// `--no-opt` evaluates nothing.
#[test]
fn no_opt_evaluates_nothing() {
    let files = [(
        "main.emel",
        "\
fn main() {
  dbg(1 + 2)
  ()
}
",
    )];
    let (_, stats) = lower_files_mono_with_stats(&files, "c", false);
    assert_eq!(stats.ceval, 0, "{stats:?}");
}

/// The length of ASCII text counts CR LF as one grapheme cluster, as the targets do; text outside
/// ASCII is left to the runtime.
#[test]
fn string_length_follows_the_grapheme_rules() {
    let files = [(
        "main.emel",
        "\
fn len(s: String) -> Int {
  String.length(s)
}

fn main() {
  dbg(len(\"a\\r\\nb\"))
  dbg(len(\"e\\u{301}\"))
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(3)), "{}", dump(&m));
    assert!(!has_lit(main, &Lit::Int(4)), "{}", dump(&m));
    assert!(!has_lit(main, &Lit::Int(2)), "{}", dump(&m));
}

/// Sorting a constant array writes each element in place while it is evaluated. With a copy of the
/// array per element, the copies of these 800 elements would take more fuel than there is, and
/// nothing would be evaluated.
#[test]
fn a_loop_that_writes_an_array_is_evaluated_without_copying_it() {
    let elems = (0..800)
        .map(|i| (i * 7919 % 20011).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "\
import Std.Array.{{Array}}

fn at(a: Array[Int], i: Int) -> Int {{
  Array.get(a, i) |> Option.or(-1)
}}

fn main() {{
  a = Array.from_list([{elems}])
  dbg(at(Array.sort_by(a, Ord.compare), 799))
  dbg(at(a, 1))
  ()
}}
"
    );
    let files = [("main.emel", source.as_str())];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.ceval >= 1, "{stats:?}");
    // The array that was sorted keeps its order.
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(7919)), "{}", dump(&m));
    let largest = (0..800).map(|i| i * 7919 % 20011).max().unwrap();
    assert!(has_lit(main, &Lit::Int(largest)), "{}", dump(&m));
}

/// The fuel bounds the length of an `Array.repeat`: an array that no memory holds is left to run,
/// and leaves the fuel to the rest.
#[test]
fn an_array_repeat_is_evaluated_within_the_fuel() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn sum(a: Array[Int], i: Int, acc: Int) -> Int {
  Array.get(a, i) match {
    Some(x) -> sum(a, i + 1, acc + x)
    None    -> acc
  }
}

fn main() {
  dbg(sum(Array.repeat(3, 2000000000), 0, 0))
  dbg(sum(Array.set(Array.repeat(3, 10000), 9999, 5), 0, 0))
  dbg(sum(Array.repeat(3, -1), 0, 7))
  ()
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.ceval >= 1, "{stats:?}");
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(30_002)), "{}", dump(&m));
    assert!(has_lit(main, &Lit::Int(7)), "{}", dump(&m));
    let calls = count(main, &|e| matches!(e, Expr::Call { .. }));
    assert_eq!(calls, 1, "{}", dump(&m));
}

/// A string counts by its length, both in the size of a value written back and in the fuel. One that
/// is too long to write back may still be read by what is evaluated; one that takes more than the
/// fuel is not made.
#[test]
fn a_string_counts_by_its_length() {
    let files = [(
        "main.emel",
        "\
fn grow(n: Int, s: String) -> String {
  if n == 0 { s } else { grow(n - 1, \"#{s}#{s}\") }
}

fn main() {
  dbg(grow(3, \"ab\"))
  dbg(grow(16, \"x\"))
  dbg(String.byte_size(grow(16, \"x\")))
  dbg(String.byte_size(grow(28, \"x\")))
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::String("ab".repeat(8))), "{}", dump(&m));
    assert!(has_lit(main, &Lit::Int(65_536)), "{}", dump(&m));
    let calls = count(main, &|e| matches!(e, Expr::Call { .. }));
    assert_eq!(calls, 2, "{calls} calls");
}

/// The calls of a recursion are remembered by a long string that they are given, and take no more fuel
/// for it than for a short one.
#[test]
fn a_recursion_over_a_long_string_is_evaluated() {
    let files = [(
        "main.emel",
        "\
fn grow(n: Int, s: String) -> String {
  if n == 0 { s } else { grow(n - 1, \"#{s}#{s}\") }
}

fn paths(s: String, i: Int, j: Int) -> Int {
  if i == 0 || j == 0 {
    String.byte_size(s)
  } else {
    (paths(s, i - 1, j) + paths(s, i, j - 1)) % 1000
  }
}

fn main() {
  dbg(paths(\"ab\", 100, 100))
  dbg(paths(grow(15, \"x\"), 100, 100))
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    assert!(!has_call(body(&m, "main")), "{}", dump(&m));
}

/// A comparison of two lists takes fuel for each element.
#[test]
fn comparisons_over_the_fuel_stay() {
    let times = FUEL / 100;
    let source = format!(
        "\
fn same(n: Int, xs: List[Int], ys: List[Int], k: Int) -> Int {{
  if n == 0 {{ k }} else {{ same(n - 1, xs, ys, if xs == ys {{ k + 1 }} else {{ k }}) }}
}}

fn main() {{
  dbg(same(100, List.range(0, 100), List.range(0, 100), 7))
  dbg(same({times}, List.range(0, 1000), List.range(0, 1000), 7))
  ()
}}
"
    );
    let (m, _) = lower_files_mono_with_stats(&[("main.emel", source.as_str())], "c", true);
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(107)), "{}", dump(&m));
    assert!(!has_lit(main, &Lit::Int(times as i32 + 7)), "{}", dump(&m));
}

/// The text of a number takes fuel like any other string: with the 16 of each step, this loop takes
/// more than all of it.
#[test]
fn the_text_of_a_number_takes_fuel() {
    let text = "#{v}".repeat(16);
    let source = format!(
        "\
fn total(n: Int, v: Int64, acc: Int) -> Int {{
  if n == 0 {{ acc }} else {{ total(n - 1, v, acc + String.byte_size(\"{text}\")) }}
}}

fn main() {{
  dbg(total(10, 9223372036854775807, 0))
  dbg(total({}, 9223372036854775807, 0))
  ()
}}
",
        FUEL / 100
    );
    let (m, _) = lower_files_mono_with_stats(&[("main.emel", source.as_str())], "c", true);
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(3040)), "{}", dump(&m));
    let answer = Lit::Int((FUEL / 100) as i32 * 304);
    assert!(!has_lit(main, &answer), "{}", dump(&m));
}

/// A list that is too long for an array of it takes fuel for the way to its end each time. The array
/// and the list take all of the fuel but for two such ways, so nothing is left for the last line.
#[test]
fn a_list_too_long_for_an_array_takes_fuel() {
    let source = format!(
        "\
import Std.Array.{{Array}}

fn main() {{
  xs = Array.to_list(Array.repeat(7, {}))
  dbg(Array.size(Array.from_list(xs)))
  dbg(Array.size(Array.from_list(xs)))
  dbg(Array.size(Array.from_list(xs)))
  dbg(String.byte_size(String.append(\"ab\", \"cde\")))
  ()
}}
",
        FUEL / 26
    );
    let (m, _) = lower_files_mono_with_stats(&[("main.emel", source.as_str())], "c", true);
    let main = body(&m, "main");
    assert!(!has_lit(main, &Lit::Int(5)), "{}", dump(&m));
}

/// Whether a string has a longer one in it, starts or ends with it, or is it, takes no reading.
#[test]
fn a_longer_string_is_not_read() {
    let doublings = if cfg!(debug_assertions) { 15 } else { 20 };
    let source = format!(
        "\
fn grow(n: Int, s: String) -> String {{
  if n == 0 {{ s }} else {{ grow(n - 1, \"#{{s}}#{{s}}\") }}
}}

fn count(n: Int, short: String, long: String, k: Int) -> Int {{
  if n == 0 {{
    k
  }} else {{
    part = String.contains(short, long) || String.starts_with(short, long) || String.ends_with(short, long)
    count(n - 1, short, long, if part || short == long {{ k }} else {{ k + 1 }})
  }}
}}

fn main() {{
  short = grow({}, \"x\")
  dbg(count({}, short, \"#{{short}}#{{short}}\", 0))
  ()
}}
",
        doublings - 1,
        FUEL / 100
    );
    let (m, _) = lower_files_mono_with_stats(&[("main.emel", source.as_str())], "c", true);
    let main = body(&m, "main");
    let answer = Lit::Int((FUEL / 100) as i32);
    assert!(has_lit(main, &answer) && !has_call(main), "{}", dump(&m));
}

/// Each node of this tree holds the same subtree twice, so there are 60 nodes and 2^60 paths. The
/// value is evaluated without following every path.
#[test]
fn a_tree_that_shares_its_subtrees_is_evaluated() {
    let files = [(
        "main.emel",
        "\
enum Tree {
  Leaf
  Node(left: Tree, right: Tree)
}

fn full(n: Int) -> Tree {
  if n == 0 {
    Leaf
  } else {
    t = full(n - 1)
    Node(left: t, right: t)
  }
}

fn depth(t: Tree) -> Int {
  t match {
    Leaf          -> 0
    Node(left, _) -> 1 + depth(left)
  }
}

fn main() {
  t = full(60)
  dbg(depth(t) * 1000)
  dbg(depth(t) + 1)
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(60_000)), "{}", dump(&m));
    assert!(has_lit(main, &Lit::Int(61)), "{}", dump(&m));
}

/// `Array.map` of a constant array is evaluated also when it was fused into a loop over positions,
/// and an array that is written keeps its value where it is read again.
#[test]
fn a_mapped_and_a_written_array_are_evaluated() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn at(a: Array[Int], i: Int) -> Int {
  Array.get(a, i) |> Option.or(-1)
}

fn shift(a: Array[Int], old: Int, i: Int) -> Int {
  if i >= Array.size(a) {
    old
  } else {
    shift(Array.set(a, i, at(a, i) + 1), old * 10 + at(a, i), i + 1)
  }
}

fn main() {
  a = Array.map(Array.from_list([1, 2, 3, 4]), |x| x + 1)
  dbg(Array.fold(a, 0, |s, x| s * 10 + x))
  dbg(shift(a, 0, 0) * 100 + at(a, 0))
  big = Array.from_list(List.filter(Array.to_list(a), |x| x > 3))
  dbg(Array.fold(big, 0, |s, x| s * 10 + x) + 7000)
  ()
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.ceval >= 1, "{stats:?}");
    let main = body(&m, "main");
    assert!(has_lit(main, &Lit::Int(2345)), "{}", dump(&m));
    assert!(has_lit(main, &Lit::Int(234_502)), "{}", dump(&m));
    assert!(has_lit(main, &Lit::Int(7045)), "{}", dump(&m));
}

/// A value written back takes its field types from the variant with the type arguments put in.
/// A field whose type names a set type parameter (`List[Item[R]]`, with `R` an effect set) is not
/// written back from the variant's declared type, which would leave the parameter in a
/// monomorphic module; the call stays instead.
#[test]
fn a_field_typed_with_a_set_parameter_is_not_written_back_unsubstituted() {
    let files = [(
        "main.emel",
        "\
effect Nap {
  suspend fn nap() -> ()
}

handler Quick: Nap {
  fn nap() { () }
}

enum Item[R] {
  Run(fn() -> () fails {} uses { R })
}

type Node[R](items: List[Item[R]])

fn empty[R]() -> Node[R] {
  Node(items: [])
}

fn napping() -> Node[{ Nap }] {
  empty()
}

fn main() {
  with Quick {
    n = napping()
    List.each(n.items, |i| {
      i match {
        Run(f) -> f()
      }
    })
  }
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    if let Err(errors) = emela_core::verify_monomorphic(&m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("{}\n{}", lines.join("\n"), dump(&m));
    }
}
