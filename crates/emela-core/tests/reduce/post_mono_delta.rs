//! Tests for the δ stage after monomorphisation (`emela_core::opt::reduce::delta`, second stage).
//!
//! Before monomorphisation a callee whose E or R still has a set type parameter is left as a call.
//! After monomorphisation every function is concrete, so an effect-polymorphic wrapper becomes a
//! candidate. The reserved bundled collection functions must stay calls in this stage too,
//! because lowering rebuilds the `CoreFns` identity map through `Monomorphized::origins`.
//!
//! The observable behaviour of the stage is checked on a real higher-order program by the mutation
//! pair `higher_order_fused.emel` / `higher_order_expanded.emel` in `emela-driver/tests/opt_diff.rs`.

use crate::support;

use emela_core::intrinsics::Builtin;
use emela_core::{Callee, Expr, FnId, Local, Module, dump};
use support::{lower_files_mono_with_stats, lower_files_with_stats};

/// The functions whose IR name starts with `prefix`. A monomorphised copy has its type arguments
/// in the name (`List.reverse[Int]`), and a written function the entry module declares keeps its
/// plain name before monomorphisation (`apply`).
fn functions(m: &Module, prefix: &str) -> Vec<FnId> {
    m.functions
        .iter()
        .filter(|(_, f)| f.name.starts_with(prefix))
        .map(|(id, _)| id)
        .collect()
}

/// The one function whose name starts with `prefix`.
fn function(m: &Module, prefix: &str) -> FnId {
    let found = functions(m, prefix);
    assert_eq!(found.len(), 1, "functions named `{prefix}*`: {found:?}");
    found[0]
}

/// The number of direct calls to any function whose name starts with `prefix` in the body of
/// `owner`. Monomorphisation may produce more than one copy of a generic function.
fn calls_to_family_in(m: &Module, owner: FnId, prefix: &str) -> usize {
    functions(m, prefix)
        .into_iter()
        .map(|f| calls_in(m, owner, f))
        .sum()
}

/// The number of direct calls to `target` in `e`.
fn direct_calls(e: &Expr, target: FnId) -> usize {
    let mut count = match e {
        Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } if *f == target => 1,
        _ => 0,
    };
    e.for_each_child(&mut |c| count += direct_calls(c, target));
    count
}

/// The number of direct calls to `target` in the body of `owner`.
fn calls_in(m: &Module, owner: FnId, target: FnId) -> usize {
    direct_calls(&m.functions[owner].body, target)
}

/// The number of direct calls to the `target_prefix` family in the bodies of the
/// `owner_prefix` family (a loop lowers to a `$go` helper of its function, so the body that
/// calls is in the family, not necessarily in the function of the same name).
fn calls_family_in_family(m: &Module, owner_prefix: &str, target_prefix: &str) -> usize {
    functions(m, owner_prefix)
        .into_iter()
        .map(|owner| calls_to_family_in(m, owner, target_prefix))
        .sum()
}

/// The number of direct calls to `target` anywhere in the module.
fn calls_anywhere(m: &Module, target: FnId) -> usize {
    m.functions
        .iter()
        .map(|(_, f)| direct_calls(&f.body, target))
        .sum()
}

/// An effect-polymorphic wrapper. Before monomorphisation `apply` has set type parameters, so δ
/// leaves its call; after monomorphisation its copy is concrete and the call is expanded.
const APPLY: &[(&str, &str)] = &[(
    "main.emel",
    "\
fn apply(f: fn(Int) -> Int, x: Int) -> Int {
  f(x)
}

fn main() {
  fs = List.map([1, 2, 3], |k| { |x| x + k })
  dbg(List.fold(fs, from: 0, f: |acc, f| acc + apply(f, 10)))
}
",
)];

/// Before monomorphisation the wrapper is left as a call: its E and R are set type parameters.
#[test]
fn an_effect_polymorphic_wrapper_is_left_before_monomorphisation() {
    let (m, stats) = lower_files_with_stats(APPLY, true);
    assert_eq!(stats.delta, 0, "{stats:?}");
    let apply = function(&m, "apply");
    assert_eq!(calls_anywhere(&m, apply), 1, "{}", dump(&m));
}

/// After monomorphisation the same call is expanded: the copy has no set type parameters, no
/// failure and no suspension, and its body is small.
#[test]
fn an_effect_polymorphic_wrapper_is_inlined_after_monomorphisation() {
    let (m, stats) = lower_files_mono_with_stats(APPLY, "c", true);
    assert_eq!(stats.delta, 1, "{stats:?}\n{}", dump(&m));
    let apply = function(&m, "apply");
    assert_eq!(calls_anywhere(&m, apply), 0, "{}", dump(&m));
}

/// The copy of a wrapper for a function that fails stays a call: no later pass takes the failure
/// away.
#[test]
fn a_wrapper_that_fails_is_left_after_monomorphisation() {
    let files = [(
        "main.emel",
        "\
error Odd

fn apply[E](f: fn(Int) -> Int fails E, x: Int) -> Int fails E {
  f(x)
}

fn half(x: Int) -> Int fails Odd {
  if x % 2 == 0 { x / 2 } else { fail Odd }
}

fn main() {
  dbg(apply(half, dbg(3)) escape { Odd -> 0 })
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let apply = function(&m, "apply");
    assert_eq!(calls_anywhere(&m, apply), 1, "{}", dump(&m));
}

/// `--no-opt` keeps the wrapper call; monomorphisation alone does not inline.
#[test]
fn no_opt_keeps_the_wrapper_after_monomorphisation() {
    let (m, stats) = lower_files_mono_with_stats(APPLY, "c", false);
    assert!(stats.is_empty(), "{stats:?}");
    let apply = function(&m, "apply");
    assert_eq!(calls_anywhere(&m, apply), 1, "{}", dump(&m));
}

/// The bundled collection functions are recorded by identity. Their monomorphised copies have
/// new function ids, so the stage's `CoreFns` map has to be rebuilt through
/// `Monomorphized::origins`; an empty map would let δ copy `List.map` and `List.reverse` into
/// `main`. Their bodies are small enough to be candidates without that map.
#[test]
fn reserved_collection_functions_are_not_inlined_after_monomorphisation() {
    let files = [(
        "main.emel",
        "\
fn next(x: Int) -> Int { x + 1 }

fn main() {
  ys = List.map([1, 2, dbg(3)], |x| next(x))
  dbg(List.reverse(ys))
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    // The `dbg` in the list keeps compile-time evaluation from computing the calls.
    // Other small functions (`next`) are expanded; the reserved collection functions are the calls
    // this test is about.
    assert!(stats.delta > 0, "{stats:?}");
    let main = function(&m, "main");
    for name in ["List.map", "List.reverse"] {
        assert_eq!(calls_to_family_in(&m, main, name), 1, "{}", dump(&m));
    }
}

/// How many times `op` occurs in the bodies of the functions whose name starts with `prefix`.
fn builtins_in(m: &Module, prefix: &str, op: Builtin) -> usize {
    fn count(e: &Expr, op: Builtin) -> usize {
        let mut n = usize::from(matches!(e, Expr::Builtin { op: found, .. } if *found == op));
        e.for_each_child(&mut |c| n += count(c, op));
        n
    }
    let found = functions(m, prefix);
    assert!(!found.is_empty(), "no `{prefix}*`: {}", dump(m));
    found
        .into_iter()
        .map(|f| count(&m.functions[f].body, op))
        .sum()
}

/// A generic function that matches on `Array.get`, at the element type `elem`.
fn generic_read(elem: &str) -> String {
    format!(
        "\
import Std.Array.{{Array}}

fn count[A](a: Array[A], i: Int, f: fn(A) -> Bool) -> Int {{
  Array.get(a, i) match {{
    Some(x) -> if f(x) {{ count(a, i + 1, f) }} else {{ i }}
    None    -> i
  }}
}}

fn main() {{
  dbg(count(Array.from_list([dbg({elem})]), 0, |x| x == {elem}))
}}
"
    )
}

/// The element type of a generic read is a type parameter before monomorphisation, so
/// `array_get_match` declines it there. In the copy it is concrete, and the read becomes a bounds
/// test and a load.
#[test]
fn a_generic_array_read_is_fused_after_monomorphisation() {
    let source = generic_read("7");
    let files = [("main.emel", source.as_str())];
    let (before, _) = lower_files_with_stats(&files, true);
    assert_eq!(builtins_in(&before, "count", Builtin::ArrayGet), 1);

    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.array_get_match > 0, "{stats:?}");
    assert_eq!(
        builtins_in(&m, "count", Builtin::ArrayGet),
        0,
        "{}",
        dump(&m)
    );
    assert_eq!(
        builtins_in(&m, "count", Builtin::ArrayLoadUnchecked),
        1,
        "{}",
        dump(&m)
    );
}

/// `()` has no representation, so a load of it has no destination: the copy keeps `Array.get`.
#[test]
fn a_generic_read_of_units_is_left_after_monomorphisation() {
    let source = generic_read("()");
    let files = [("main.emel", source.as_str())];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    assert_eq!(
        builtins_in(&m, "count", Builtin::ArrayGet),
        1,
        "{}",
        dump(&m)
    );
    assert_eq!(builtins_in(&m, "count", Builtin::ArrayLoadUnchecked), 0);
}

/// A trait method whose body binds the read it returns. Before monomorphisation the call in
/// `read` is a dispatch entry, so δ leaves it and no fusion sees an `Array.get` scrutinee:
/// `read` matches on the call's result. After monomorphisation the call is to the impl
/// function, δ copies its body into `read`, and the match is on the copied read behind the
/// parameter bindings δ left. Forwarding and the Option fusions run again after δ, so the
/// copied read fuses instead of making a `Some` in `read`.
#[test]
fn a_trait_read_copied_by_delta_is_fused_after_monomorphisation() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

type Box(a: Array[Int])

trait Getter {
  fn get(self, i: Int) -> Option[Int]
}

impl Box: Getter {
  fn get(self, i) {
    t = Array.get(self.a, i)
    t
  }
}

fn read(b: Box, i: Int) -> Int {
  t = Getter.get(b, i)
  t match {
    Some(x) -> x
    None -> -1
  }
}

fn main() {
  b = Box(a: Array.from_list([dbg(10), dbg(20)]))
  dbg(read(b, 1))
  dbg(read(b, 5))
}
",
    )];
    let (before, before_stats) = lower_files_with_stats(&files, true);
    assert_eq!(before_stats.array_get_match, 0, "{before_stats:?}");
    assert_eq!(
        builtins_in(&before, "read", Builtin::ArrayGet),
        0,
        "{}",
        dump(&before)
    );

    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.array_get_match > 0, "{stats:?}\n{}", dump(&m));
    // δ also copies `read` into `main`, so both call sites fuse there; the impl function's own
    // body still returns the read.
    assert_eq!(
        builtins_in(&m, "main", Builtin::ArrayGet),
        0,
        "{}",
        dump(&m)
    );
    assert_eq!(
        builtins_in(&m, "main", Builtin::ArrayLoadUnchecked),
        2,
        "{}",
        dump(&m)
    );
}

/// A generic `Option.or` on a let-bound read. Forwarding moves the read into the call before
/// monomorphisation, but the element type is still a type parameter there, so `option_or`
/// declines it. The recursion keeps δ from copying the body to the call site, where the type
/// argument would already be concrete. In the monomorphic copy the element type is concrete and
/// the read fuses.
#[test]
fn a_generic_let_bound_read_or_is_fused_after_monomorphisation() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn or_default[A](a: Array[A], i: Int, d: A) -> A {
  t = Array.get(a, i)
  r = Option.or(t, d)
  if i == 0 { r } else { or_default(a, i - 1, r) }
}

fn main() {
  dbg(or_default(Array.from_list([dbg(7)]), 5, -1))
}
",
    )];
    let (before, before_stats) = lower_files_with_stats(&files, true);
    assert_eq!(before_stats.option_or, 0, "{before_stats:?}");
    assert_eq!(
        builtins_in(&before, "or_default", Builtin::ArrayGetOr),
        0,
        "{}",
        dump(&before)
    );

    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.option_or > 0, "{stats:?}\n{}", dump(&m));
    assert_eq!(
        builtins_in(&m, "or_default", Builtin::ArrayGet),
        0,
        "{}",
        dump(&m)
    );
    assert_eq!(
        builtins_in(&m, "or_default", Builtin::ArrayGetOr),
        1,
        "{}",
        dump(&m)
    );
}

/// The same generic `Option.or` at the element type `()`. After monomorphisation the call
/// carries no type arguments, so the element type is the callee copy's result type: `()`. It
/// has no representation, so `option_or` deopts on that fallback and the copy keeps
/// `Array.get` with no `ArrayGetOr` (which would carry a value without a representation).
#[test]
fn a_generic_let_bound_read_or_of_units_is_left_after_monomorphisation() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn or_default[A](a: Array[A], i: Int, d: A) -> A {
  t = Array.get(a, i)
  r = Option.or(t, d)
  if i == 0 { r } else { or_default(a, i - 1, r) }
}

fn main() {
  dbg(or_default(Array.from_list([dbg(())]), 5, ()))
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert_eq!(
        builtins_in(&m, "or_default", Builtin::ArrayGetOr),
        0,
        "{stats:?}\n{}",
        dump(&m)
    );
    assert_eq!(
        builtins_in(&m, "or_default", Builtin::ArrayGet),
        1,
        "{}",
        dump(&m)
    );
}

/// The number of indirect calls in `e`.
fn indirect_calls(e: &Expr) -> usize {
    let mut count = usize::from(matches!(
        e,
        Expr::Call {
            callee: Callee::Indirect(_),
            ..
        }
    ));
    e.for_each_child(&mut |c| count += indirect_calls(c));
    count
}

/// The number of indirect calls in the bodies of the functions whose name starts with `prefix`.
fn indirect_in_family(m: &Module, prefix: &str) -> usize {
    functions(m, prefix)
        .into_iter()
        .map(|f| indirect_calls(&m.functions[f].body))
        .sum()
}

/// The number of lambdas in `e`.
fn lambdas(e: &Expr) -> usize {
    let mut count = usize::from(matches!(e, Expr::Lambda { .. }));
    e.for_each_child(&mut |c| count += lambdas(c));
    count
}

/// The number of lambdas in the bodies of the functions whose name starts with `prefix`.
fn lambdas_in_family(m: &Module, prefix: &str) -> usize {
    functions(m, prefix)
        .into_iter()
        .map(|f| lambdas(&m.functions[f].body))
        .sum()
}

/// Whether `e` contains a direct call to one of `targets`.
fn contains_direct_call(e: &Expr, targets: &[FnId]) -> bool {
    let here = matches!(
        e,
        Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } if targets.contains(f)
    );
    here || {
        let mut found = false;
        e.for_each_child(&mut |c| found |= contains_direct_call(c, targets));
        found
    }
}

/// The number of reads of `var` in `e`.
fn var_reads(e: &Expr, var: Local) -> usize {
    let mut count = usize::from(matches!(e, Expr::Var(v) if *v == var));
    e.for_each_child(&mut |c| count += var_reads(c, var));
    count
}

/// The first `let` in `e` (pre-order) whose value calls one of `targets`, with the reads of its
/// variable in its body.
fn let_binding_calling(e: &Expr, targets: &[FnId]) -> Option<(Local, usize)> {
    if let Expr::Let { var, value, body } = e
        && contains_direct_call(value, targets)
    {
        return Some((*var, var_reads(body, *var)));
    }
    let mut found = None;
    e.for_each_child(&mut |c| {
        if found.is_none() {
            found = let_binding_calling(c, targets);
        }
    });
    found
}

/// The names of the direct calls in `e`, in pre-order.
fn direct_call_names(e: &Expr, m: &Module, out: &mut Vec<String>) {
    if let Expr::Call {
        callee: Callee::Direct { f, .. },
        ..
    } = e
    {
        out.push(m.functions[*f].name.clone());
    }
    e.for_each_child(&mut |c| direct_call_names(c, m, out));
}

/// The probe shape measured in `docs/ir-optimization-measurement.md` §5: the effect-polymorphic wrapper
/// `apply` is left as a call before monomorphisation, δ copies it into the loop afterwards, and
/// the copy leaves a let-bound lambda and an indirect call that only β removes. β runs once in
/// the post-δ block, after ζ stripped δ's parameter bindings and before the Option fusions run
/// again, so the loop keeps neither.
#[test]
fn a_let_lambda_copied_by_delta_into_a_loop_is_beta_reduced() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn apply(f: fn(Float) -> Float, x: Float) -> Float {
  f(x)
}

fn at[A](a: Array[A], i: Int) -> A {
  Array.get(a, i) match {
    Some(x) -> x
    None    -> panic(\"out of range\")
  }
}

fn sum_after_apply(a: Array[Float], k: Float) -> Float {
  loop go(i: 0, acc: 0.0) {
    if i < Array.size(a) {
      go(i + 1, acc + apply(|v| v * k + 1.0, at(a, i)))
    } else {
      acc
    }
  }
}

fn main() {
  a = Array.from_list([dbg(1.0), 2.0, 3.0])
  dbg(sum_after_apply(a, 2.0))
  ()
}
",
    )];
    let (before, before_stats) = lower_files_with_stats(&files, true);
    assert_eq!(
        calls_family_in_family(&before, "sum_after_apply", "apply"),
        1,
        "{}",
        dump(&before)
    );
    assert_eq!(indirect_in_family(&before, "sum_after_apply"), 0);

    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(
        stats.beta > before_stats.beta,
        "beta applied again after mono-δ: before {}, after {stats:?}\n{}",
        before_stats.beta,
        dump(&m)
    );
    assert_eq!(
        calls_family_in_family(&m, "sum_after_apply", "apply"),
        0,
        "{}",
        dump(&m)
    );
    assert_eq!(indirect_in_family(&m, "sum_after_apply"), 0, "{}", dump(&m));
    assert_eq!(lambdas_in_family(&m, "sum_after_apply"), 0, "{}", dump(&m));
}

/// An argument a copied lambda reads twice is still evaluated once: δ binds it to a local
/// before the body, β binds the lambda's parameter to that local, and ζ removes the parameter
/// binding, so the (possibly effectful, possibly defecting) argument expression is evaluated
/// exactly once and the local is read twice.
#[test]
fn an_effectful_argument_read_twice_is_evaluated_once() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn apply(f: fn(Float) -> Float, x: Float) -> Float {
  f(x)
}

fn tick(x: Float, n: Int) -> Float {
  if n == 0 {
    dbg(x)
    x
  } else {
    tick(x, n - 1)
  }
}

fn at[A](a: Array[A], i: Int) -> A {
  Array.get(a, i) match {
    Some(x) -> x
    None    -> panic(\"out of range\")
  }
}

fn accum_tick(a: Array[Float]) -> Float {
  loop go(i: 0, acc: 0.0) {
    if i < Array.size(a) {
      go(i + 1, acc + apply(|v| v + v, tick(at(a, i), 2)))
    } else {
      acc
    }
  }
}

fn main() {
  dbg(tick(0.0, 0))
  dbg(accum_tick(Array.from_list([dbg(1.0), 2.0])))
  ()
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.beta > 0, "{stats:?}\n{}", dump(&m));
    assert_eq!(indirect_in_family(&m, "accum_tick"), 0, "{}", dump(&m));
    assert_eq!(lambdas_in_family(&m, "accum_tick"), 0, "{}", dump(&m));
    assert_eq!(
        calls_family_in_family(&m, "accum_tick", "tick"),
        1,
        "{}",
        dump(&m)
    );
    let ticks = functions(&m, "tick");
    let (var, reads) = functions(&m, "accum_tick")
        .into_iter()
        .find_map(|owner| let_binding_calling(&m.functions[owner].body, &ticks))
        .unwrap_or_else(|| panic!("no let binds the tick call:\n{}", dump(&m)));
    assert_eq!(
        reads,
        2,
        "the argument local is read twice by the expanded body ({var:?}):\n{}",
        dump(&m)
    );
}

/// Two arguments keep their order through δ and β: the lets bind the first argument before the
/// second, even though the lambda reads them in the other order.
#[test]
fn two_arguments_keep_their_order_through_delta_and_beta() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn apply2(f: fn(Float, Float) -> Float, a: Float, b: Float) -> Float {
  f(a, b)
}

fn tick_one(x: Float, n: Int) -> Float {
  if n == 0 {
    dbg(x)
    x
  } else {
    tick_one(x, n - 1)
  }
}

fn tick_two(x: Float, n: Int) -> Float {
  if n == 0 {
    dbg(x)
    x
  } else {
    tick_two(x, n - 1)
  }
}

fn at[A](a: Array[A], i: Int) -> A {
  Array.get(a, i) match {
    Some(x) -> x
    None    -> panic(\"out of range\")
  }
}

fn accum_order(a: Array[Float]) -> Float {
  loop go(i: 0, acc: 0.0) {
    if i < Array.size(a) {
      go(i + 1, acc + apply2(|x, y| y + x, tick_one(at(a, i), 1), tick_two(at(a, i), 2)))
    } else {
      acc
    }
  }
}

fn main() {
  dbg(tick_one(0.0, 0))
  dbg(tick_two(0.0, 0))
  dbg(accum_order(Array.from_list([dbg(1.0), 2.0])))
  ()
}
",
    )];
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(stats.beta > 0, "{stats:?}\n{}", dump(&m));
    assert_eq!(indirect_in_family(&m, "accum_order"), 0, "{}", dump(&m));
    assert_eq!(lambdas_in_family(&m, "accum_order"), 0, "{}", dump(&m));
    assert_eq!(
        calls_family_in_family(&m, "accum_order", "tick_one"),
        1,
        "{}",
        dump(&m)
    );
    assert_eq!(
        calls_family_in_family(&m, "accum_order", "tick_two"),
        1,
        "{}",
        dump(&m)
    );
    let mut order = Vec::new();
    for owner in functions(&m, "accum_order") {
        direct_call_names(&m.functions[owner].body, &m, &mut order);
    }
    let one = order
        .iter()
        .position(|n| n.starts_with("tick_one"))
        .expect("tick_one is called");
    let two = order
        .iter()
        .position(|n| n.starts_with("tick_two"))
        .expect("tick_two is called");
    assert!(one < two, "call order {order:?}:\n{}", dump(&m));
}

/// A lambda used twice is not expanded: β's precondition of exactly one use holds after
/// monomorphisation too, even though the post-δ β pass runs in the same module (it expands the
/// `apply` call in `main`). δ expands `twice` into `main` before monomorphisation, so the
/// twice-used lambda is the one `main` holds.
#[test]
fn a_lambda_used_twice_is_not_expanded_after_monomorphisation() {
    let files = [(
        "main.emel",
        "\
fn apply(f: fn(Float) -> Float, x: Float) -> Float {
  f(x)
}

fn twice(x: Float) -> Float {
  g = |v| v + x
  g(1.0) + g(x)
}

fn main() {
  dbg(twice(dbg(2.0)))
  dbg(apply(|v| v * 2.0, dbg(3.0)))
  ()
}
",
    )];
    let (_, before_stats) = lower_files_with_stats(&files, true);
    let (m, stats) = lower_files_mono_with_stats(&files, "c", true);
    assert!(
        stats.beta > before_stats.beta,
        "beta ran after mono-δ: before {}, after {stats:?}\n{}",
        before_stats.beta,
        dump(&m)
    );
    assert_eq!(lambdas_in_family(&m, "main"), 1, "{}", dump(&m));
    assert_eq!(indirect_in_family(&m, "main"), 2, "{}", dump(&m));
}

/// A recursive generic function is left recursive by δ (it is on a call cycle and its tail call
/// is a loop), while the wrapper copied into it is expanded and the indirect call of its
/// parameter — not a let-bound lambda, so no β candidate — stays.
#[test]
fn a_recursive_generic_function_through_delta_keeps_its_recursion() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn apply[A](f: fn(A) -> A, x: A) -> A {
  f(x)
}

fn down[A](a: Array[A], i: Int, f: fn(A) -> A, z: A) -> A {
  if i == 0 {
    apply(f, z)
  } else {
    down(a, i - 1, f, apply(f, z))
  }
}

fn main() {
  dbg(down(Array.from_list([dbg(1.0)]), 2, |v| v + 1.0, 0.0))
  ()
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let down = function(&m, "down");
    assert_eq!(calls_to_family_in(&m, down, "apply"), 0, "{}", dump(&m));
    // The self tail call is a loop by then (loopification), not a direct call; δ leaves the
    // loop (and the function) alone instead of copying it.
    fn loops(e: &Expr) -> usize {
        let mut count = usize::from(matches!(e, Expr::Loop { .. }));
        e.for_each_child(&mut |c| count += loops(c));
        count
    }
    assert!(
        loops(&m.functions[down].body) >= 1,
        "the recursive loop stays:\n{}",
        dump(&m)
    );
    assert!(
        indirect_in_family(&m, "down") >= 1,
        "the parameter call stays indirect:\n{}",
        dump(&m)
    );
    assert_eq!(lambdas_in_family(&m, "down"), 0, "{}", dump(&m));
}

/// The merge sort of the std is generic; its copy wraps no element in a `Some`.
#[test]
fn the_sort_of_an_array_reads_without_options() {
    let files = [(
        "main.emel",
        "\
import Std.Array.{Array}

fn main() {
  dbg(Array.to_list(Array.sort_by(Array.from_list([dbg(2), 1]), Ord.compare)))
}
",
    )];
    let (m, _) = lower_files_mono_with_stats(&files, "c", true);
    let name = "Std.Array.merge_runs";
    assert_eq!(builtins_in(&m, name, Builtin::ArrayGet), 0, "{}", dump(&m));
    assert_eq!(builtins_in(&m, name, Builtin::ArrayLoadUnchecked), 4);
}
