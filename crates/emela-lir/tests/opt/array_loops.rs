//! Tests for the loops over arrays that run without the tests of every turn
//! (`emela_lir::opt::array_loops`).
//!
//! Programs are lowered with the Core IR optimisations on, monomorphised, converted to the Flow IR, and given to `opt::run_flow_with` with only this pass on. A test looks at the
//! counters and at the operations the pass makes: `$Array.store_unchecked` and `array_own` for an
//! array written in place, `array_new` for one that a loop fills. Every result must pass the
//! verifier, and once more after reference counting, which checks that every copy of a turn
//! releases what it holds.
//!
//! That the programs still do the same is tested where they run:
//! `emela-codegen-c/tests/programs/array_loops_*.emel`.

use crate::support;

use emela_core::{Builtin, Roots, monomorphize_from};
use emela_lir::opt::{self, LirRules, Options, Stats};
use emela_lir::{
    Const, Module, Operand, PrimOp, PrimTy, RuntimeOp, Stmt, Value, dump, from_core, to_heap_with,
    verify,
};
use support::try_lower_with_opt;

/// `at` stops at a position outside of the array, as an index does.
const AT: &str = "\
import Std.Array.{Array}

fn at(a: Array[Float], i: Int) -> Float {
  Array.get(a, i) match {
    Some(x) -> x
    None -> panic(\"no element\")
  }
}
";

/// Every function of the program, for the arguments its types allow rather than those of a `main`.
fn flow(src: &str) -> Module {
    let src = format!("{AT}{src}");
    let core = try_lower_with_opt(
        &[("main.emel", &src)],
        Roots::All,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        true,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    // Those of the bundled modules have a qualified name.
    let own = core.functions.iter().filter(|(_, f)| !f.name.contains('.'));
    let roots: Vec<_> = own.map(|(id, _)| id).collect();
    let (core, _) = monomorphize_from(&core, &roots);
    from_core(core).unwrap_or_else(|errors| {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("conversion errors:\n{}", lines.join("\n"));
    })
}

fn only_array_loops(on: bool) -> Options {
    let mut rules = LirRules::none();
    rules.array_loops = on;
    Options { rules }
}

fn check(m: &Module) {
    if let Err(errors) = verify(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("invalid LIR:\n{}\n{}", lines.join("\n"), dump(m));
    }
}

/// The module after the pass, with what the pass counted.
fn looped(src: &str) -> (Module, Stats) {
    let mut m = flow(src);
    let stats = opt::run_flow_with(&mut m, only_array_loops(true));
    check(&m);
    let mut heap = m.clone();
    to_heap_with(&mut heap, false);
    check(&heap);
    (m, stats)
}

fn count(m: &Module, is: impl Fn(&Value) -> bool) -> usize {
    m.functions
        .iter()
        .flat_map(|(_, f)| f.stmts.iter())
        .filter(|(_, s)| matches!(s, Stmt::Let { value, .. } if is(value)))
        .count()
}

fn builtins(m: &Module, wanted: Builtin) -> usize {
    count(
        m,
        |v| matches!(v, Value::Builtin { op, .. } if *op == wanted),
    )
}

fn runtime(m: &Module, wanted: RuntimeOp) -> usize {
    count(
        m,
        |v| matches!(v, Value::Runtime { op, .. } if *op == wanted),
    )
}

/// Whether a loop counts a position without wrapping, which only the new loops do.
fn counts_positions(m: &Module) -> bool {
    count(m, |v| {
        matches!(
            v,
            Value::Prim {
                ty: PrimTy::Pos,
                ..
            }
        )
    }) > 0
}

/// Asserts that the new loops write no array in place.
fn writes_nothing_in_place(m: &Module) {
    assert_eq!(builtins(m, Builtin::ArrayStoreUnchecked), 0, "{}", dump(m));
    assert_eq!(runtime(m, RuntimeOp::ArrayOwn), 0, "{}", dump(m));
}

const SUM: &str = "
fn sum(a: Array[Float], lo: Int, hi: Int) -> Float {
  loop go(i: lo, s: 0.0) { if i < hi { go(i + 1, s + at(a, i)) } else { s } }
}
";

/// A loop whose turns are one region gets the new loop in front of it.
#[test]
fn a_loop_that_reads_gets_a_loop_in_front() {
    let (m, stats) = looped(SUM);
    assert_eq!((stats.array_loops, stats.array_fills), (1, 0));
    assert_eq!(stats.array_loop_deopts, 0);
    assert!(counts_positions(&m), "{}", dump(&m));
    writes_nothing_in_place(&m);
}

/// With the flag off, and without optimisation, the stage changes nothing.
#[test]
fn the_flag_turns_the_pass_off() {
    let mut m = flow(SUM);
    let before = dump(&m);
    let stats = opt::run_flow_with(&mut m, only_array_loops(false));
    assert_eq!((stats.array_loops, stats.array_loop_deopts), (0, 0));
    assert_eq!(opt::run_flow(&mut m, false).array_loops, 0);
    assert_eq!(dump(&m), before);
}

/// The array is taken once, in front of the loop, and then written without a test. The old loop
/// keeps its `Array.set` for the turns that are left to it.
#[test]
fn a_loop_that_writes_in_every_turn_writes_in_place() {
    let (m, stats) = looped(
        "
fn axpy(y: Array[Float], x: Array[Float], k: Float, n: Int) -> Array[Float] {
  loop go(i: 0, y:) {
    if i == n { y } else { go(i + 1, Array.set(y, i, at(y, i) + k * at(x, i))) }
  }
}
",
    );
    assert_eq!(stats.array_loops, 1);
    assert_eq!(runtime(&m, RuntimeOp::ArrayOwn), 1, "{}", dump(&m));
    assert_eq!(builtins(&m, Builtin::ArrayStoreUnchecked), 1);
    assert_eq!(builtins(&m, Builtin::ArraySet), 1);
}

/// One loop for a nest of two: the inner turns get a loop of their own, inside the old one.
#[test]
fn the_inner_turns_of_a_flat_nest_get_a_loop() {
    let (m, stats) = looped(
        "
fn scale(a: Array[Float], rows: Int, columns: Int) -> Array[Float] {
  loop go(i: 0, j: 0, a:) {
    if i == rows {
      a
    } else if j == columns {
      go(i + 1, 0, a)
    } else {
      p = i * columns + j
      go(i, j + 1, Array.set(a, p, at(a, p) * 2.0))
    }
  }
}
",
    );
    assert_eq!((stats.array_loops, stats.array_loop_deopts), (1, 0));
    assert_eq!(runtime(&m, RuntimeOp::ArrayOwn), 1, "{}", dump(&m));
    assert_eq!(builtins(&m, Builtin::ArrayStoreUnchecked), 1);
}

/// `$Array.map_range` of a function that needs no check becomes a loop, and the builtin goes.
#[test]
fn a_range_without_checks_is_only_a_loop() {
    let (m, stats) = looped(
        "
fn squares(n: Int) -> Array[Int] {
  Array.from_list(List.range(0, n).map(|i| i * i))
}
",
    );
    assert_eq!((stats.array_loops, stats.array_fills), (1, 1));
    assert_eq!(runtime(&m, RuntimeOp::ArrayNew), 1, "{}", dump(&m));
    assert_eq!(builtins(&m, Builtin::ArrayMapRange), 0, "{}", dump(&m));
}

/// The builtin stays for a range that the checks turn down.
#[test]
fn a_range_with_checks_keeps_the_builtin() {
    let (m, stats) = looped(
        "
fn rest(a: Array[Float], from: Int, n: Int) -> Array[Float] {
  Array.from_list(List.range(0, n).map(|i| at(a, from + i)))
}
",
    );
    assert_eq!((stats.array_loops, stats.array_fills), (1, 1));
    assert_eq!(runtime(&m, RuntimeOp::ArrayNew), 1, "{}", dump(&m));
    assert_eq!(builtins(&m, Builtin::ArrayMapRange), 1, "{}", dump(&m));
}

/// Elements that are references are counted, so no loop fills or writes their array by itself.
#[test]
fn an_array_of_references_is_not_written_in_place() {
    let (m, stats) = looped(
        "
fn names(n: Int) -> Array[String] {
  Array.from_list(List.range(0, n).map(|i| \"n#{i}\"))
}

fn replaced(a: Array[String], b: Array[Float], n: Int) -> Array[String] {
  loop go(i: 0, a:) {
    if i == n { a } else { go(i + 1, Array.set(a, i, if at(b, i) > 0.0 { \"p\" } else { \"n\" })) }
  }
}
",
    );
    assert_eq!(stats.array_fills, 0);
    assert_eq!(builtins(&m, Builtin::ArrayMapRange), 1);
    writes_nothing_in_place(&m);
}

/// After `b = Array.set(a, …)` in place, `a` would show the new element.
#[test]
fn a_turn_that_reads_the_old_state_does_not_write_in_place() {
    let (m, _) = looped(
        "
fn both(a: Array[Float], n: Int) -> (Array[Float], Float) {
  loop go(i: 0, s: 0.0, a:) {
    if i == n {
      (a, s)
    } else {
      b = Array.set(a, i, at(a, i) * 2.0)
      go(i + 1, s + at(a, i), b)
    }
  }
}
",
    );
    writes_nothing_in_place(&m);
}

/// The old state lives on in another variable of the loop.
#[test]
fn a_turn_that_hands_on_the_old_state_does_not_write_in_place() {
    let (m, _) = looped(
        "
fn previous(a: Array[Float], n: Int) -> (Array[Float], Array[Float]) {
  loop go(i: 0, old: a, a:) {
    if i == n { (old, a) } else { go(i + 1, a, Array.set(a, i, at(a, i) + 1.0)) }
  }
}
",
    );
    writes_nothing_in_place(&m);
}

/// Taking the array in front of the loop would copy one that this loop may never write.
#[test]
fn a_turn_that_can_leave_without_a_write_does_not_write_in_place() {
    let (m, _) = looped(
        "
fn until(a: Array[Float], stop: Float, n: Int) -> (Array[Float], Int) {
  loop go(i: 0, a:) {
    if i == n {
      (a, -1)
    } else {
      x = at(a, i)
      if x > stop { (a, i) } else { go(i + 1, Array.set(a, i, x + 1.0)) }
    }
  }
}

fn some(a: Array[Float], n: Int) -> Array[Float] {
  loop go(i: 0, a:) {
    if i == n {
      a
    } else if at(a, i) > 1.0 {
      go(i + 1, Array.set(a, i, 1.0))
    } else {
      go(i + 1, a)
    }
  }
}
",
    );
    writes_nothing_in_place(&m);
}

/// Asserts that the only loop of the program stays the only one.
fn left_alone(src: &str) {
    let mut m = flow(src);
    let before = dump(&m);
    let stats = opt::run_flow_with(&mut m, only_array_loops(true));
    assert_eq!(
        (stats.array_loops, stats.array_loop_deopts),
        (0, 1),
        "{before}"
    );
    assert_eq!(dump(&m), before);
}

/// A call may do anything, and costs more than the tests.
#[test]
fn a_turn_that_calls_is_left_alone() {
    left_alone(
        "
fn sum(a: Array[Float], n: Int, f: fn(Float) -> Float fails {} uses {}) -> Float {
  loop go(i: 0, s: 0.0) { if i < n { go(i + 1, s + f(at(a, i))) } else { s } }
}
",
    );
}

/// The step is not a number known at compile time, or not the same on every way.
#[test]
fn a_counter_without_one_step_is_left_alone() {
    left_alone(
        "
fn sum(a: Array[Float], n: Int, step: Int) -> Float {
  loop go(i: 0, s: 0.0) { if i < n { go(i + step, s + at(a, i)) } else { s } }
}
",
    );
    left_alone(
        "
fn sum(a: Array[Float], n: Int) -> Float {
  loop go(i: 0, s: 0.0) {
    if i < n {
      x = at(a, i)
      if x > 0.0 { go(i + 1, s + x) } else { go(i + 2, s) }
    } else {
      s
    }
  }
}
",
    );
}

/// A loop that counts down (`i - 1`) gets a fast loop driven by a virtual positive trip counter.
#[test]
fn a_loop_from_the_end_gets_a_fast_loop() {
    let (m, stats) = looped(
        "
fn sum(a: Array[Float], n: Int) -> Float {
  loop go(i: n - 1, s: 0.0) { if i < 0 { s } else { go(i - 1, s + at(a, i)) } }
}
",
    );
    assert_eq!((stats.array_loops, stats.array_loop_deopts), (1, 0));
    writes_nothing_in_place(&m);

    // Countdown write (`refill` from fannkuch-redux): writes in place.
    let (m2, stats2) = looped(
        "
fn refill(count: Array[Int], r: Int) -> Array[Int] {
  if r == 1 { count } else { refill(Array.set(count, r - 1, r), r - 1) }
}
",
    );
    assert_eq!((stats2.array_loops, stats2.array_loop_deopts), (1, 0));
    assert_eq!(runtime(&m2, RuntimeOp::ArrayOwn), 1, "{}", dump(&m2));
    assert_eq!(builtins(&m2, Builtin::ArrayStoreUnchecked), 1);
}

/// Opposite-direction coupled counters (`lo + 1`, `hi - 1`, as in `fannkuch-redux` `flip`) get a
/// fast in-place loop with half-trip limit `(lo + hi + 1) >> 1`.
#[test]
fn opposite_direction_flip_writes_in_place() {
    let (m, stats) = looped(
        "
fn at_int(a: Array[Int], i: Int) -> Int {
  Array.get(a, i) match {
    Some(x) -> x
    None -> panic(\"no element\")
  }
}

fn flip(perm: Array[Int], lo: Int, hi: Int) -> Array[Int] {
  if lo >= hi {
    perm
  } else {
    x = at_int(perm, lo)
    y = at_int(perm, hi)
    flip(Array.set(Array.set(perm, lo, y), hi, x), lo + 1, hi - 1)
  }
}
",
    );
    assert_eq!((stats.array_loops, stats.array_loop_deopts), (1, 0));
    assert_eq!(runtime(&m, RuntimeOp::ArrayOwn), 1, "{}", dump(&m));
    assert_eq!(
        builtins(&m, Builtin::ArrayStoreUnchecked),
        2,
        "{}",
        dump(&m)
    );
}

/// Arrays of reference-free value-aggregate records (such as `Body` in `n-body`) write in place
/// via `ArrayStoreUnchecked`, and loops calling a pure scalar external (such as `sqrt`) qualify.
#[test]
fn value_aggregates_and_pure_scalar_externals_write_in_place() {
    let (m, stats) = looped(
        "
@external(js, \"Math.sqrt\")
@external(c, \"sqrt\")
pure fn my_sqrt(x: Float) -> Float

type Body(x: Float, vx: Float)

fn at_body(bs: Array[Body], i: Int) -> Body {
  Array.get(bs, i) match {
    Some(b) -> b
    None -> panic(\"out\")
  }
}

fn step(bs: Array[Body], i: Int, dt: Float) -> Array[Body] {
  if i >= Array.size(bs) {
    bs
  } else {
    b = at_body(bs, i)
    moved = Body(x: b.x + dt * my_sqrt(b.vx * b.vx), vx: b.vx)
    step(Array.set(bs, i, moved), i + 1, dt)
  }
}
",
    );
    assert_eq!((stats.array_loops, stats.array_loop_deopts), (1, 0));
    assert_eq!(runtime(&m, RuntimeOp::ArrayOwn), 1, "{}", dump(&m));
    assert_eq!(
        builtins(&m, Builtin::ArrayStoreUnchecked),
        1,
        "{}",
        dump(&m)
    );
}

/// A loop that has nothing to do with arrays is not counted either.
#[test]
fn a_loop_without_arrays_is_not_looked_at() {
    let (_, stats) = looped(
        "
fn sum(n: Int) -> Int {
  loop go(i: 0, s: 0) { if i < n { go(i + 1, s + i * i) } else { s } }
}
",
    );
    assert_eq!((stats.array_loops, stats.array_loop_deopts), (0, 0));
}

/// A turn that goes on only where the position is in the array says nothing about the first turn:
/// the checks before the new loop compare its counter with 0.
#[test]
fn a_position_that_ends_the_loop_is_checked_in_front_of_it() {
    let (m, stats) = looped(
        "
fn sum(a: Array[Float], lo: Int, hi: Int) -> Float {
  loop go(i: lo, s: 0.0) {
    if i >= hi {
      s
    } else {
      Array.get(a, i) match {
        Some(x) -> go(i + 1, s + x)
        None -> 0.0 - s
      }
    }
  }
}
",
    );
    assert_eq!(stats.array_loops, 1);
    let floors = count(&m, |v| {
        matches!(v, Value::Prim { op: PrimOp::Le, ty: PrimTy::I64, args }
            if args[0] == Operand::Const(Const::Int64(0)))
    });
    assert_eq!(floors, 1, "{}", dump(&m));
}

/// CodeRabbit #1: stepping by `i32::MIN` must neither panic on `.abs()` in debug builds nor wrap
/// negative and misclassify a counter in release builds.
#[test]
fn a_step_of_i32_min_is_left_alone() {
    left_alone(
        "
fn sum_min_step(a: Array[Float], n: Int) -> Float {
  loop go(i: 0, s: 0.0) {
    if i < n { go(i + (-2147483647 - 1), s + at(a, i)) } else { s }
  }
}
",
    );

    // Direct LIR construction guarantees `Const::Int(i32::MIN)` reaches `array_loops::turn::step`
    // regardless of Core constant folding.
    let mut core = emela_core::Module::new();
    let arr_ty = core.intern(emela_core::Type::Array(emela_core::TypeId::INT));
    let mut b = emela_lir::FnBuilder::new(&core, "step_i32_min");
    b.set_ret(emela_core::TypeId::INT);
    let a = b.param("a", arr_ty);
    let n = b.param("n", emela_core::TypeId::INT);
    let out = b.var("out", emela_core::TypeId::INT);
    let i = b.var("i", emela_core::TypeId::INT);
    let s = b.var("s", emela_core::TypeId::INT);
    b.loop_(
        Some(out),
        vec![(i, Const::Int(0).into()), (s, Const::Int(0).into())],
        |b| {
            let cond = b.assign(
                "cond",
                emela_core::TypeId::BOOL,
                Value::Prim {
                    op: PrimOp::Lt,
                    ty: PrimTy::I32,
                    args: vec![i.into(), n.into()],
                },
            );
            let res = b.var("res", emela_core::TypeId::INT);
            b.if_(
                Some(res),
                cond,
                |b| {
                    let elem = b.assign(
                        "elem",
                        emela_core::TypeId::INT,
                        Value::Builtin {
                            op: Builtin::ArrayGetOr,
                            args: vec![a.into(), i.into(), Const::Int(0).into()],
                        },
                    );
                    let next_i = b.assign(
                        "next_i",
                        emela_core::TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![i.into(), Const::Int(i32::MIN).into()],
                        },
                    );
                    let next_s = b.assign(
                        "next_s",
                        emela_core::TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![s.into(), elem.into()],
                        },
                    );
                    b.term(emela_lir::Term::Recur(vec![next_i.into(), next_s.into()]));
                },
                |b| b.term(emela_lir::Term::Yield(Some(s.into()))),
            );
            b.term(emela_lir::Term::Yield(Some(res.into())));
        },
    );
    b.term(emela_lir::Term::Return(Some(out.into())));
    let func = b.finish();
    let mut m = Module::new(core);
    m.add(func);
    let stats = opt::run_flow_with(&mut m, only_array_loops(true));
    assert_eq!(stats.array_loops, 0, "{}", dump(&m));
    check(&m);
}

/// CodeRabbit #2: 32-bit `Int` bound expressions such as `i < n + 1 && i < Array.size(a)` must
/// evaluate `n + 1` in wrapping 32-bit `Int` arithmetic BEFORE sign-extending to `Int64`, so
/// `n = 2147483647` wraps to `-2147483648` and runs 0 iterations.
#[test]
fn wrapping_int_bound_preserves_32bit_arithmetic() {
    let (m, stats) = looped(
        "
fn at_int(a: Array[Int], i: Int) -> Int {
  Array.get(a, i) match {
    Some(x) -> x
    None -> panic(\"no element\")
  }
}

fn sum_wrap(a: Array[Int], n: Int) -> Int {
  loop go(i: 0, s: 0) {
    if i < n + 1 && i < Array.size(a) {
      go(i + 1, s + at_int(a, i))
    } else {
      s
    }
  }
}
",
    );
    assert_eq!(stats.array_loops, 1, "{}", dump(&m));
    let dumped = dump(&m);
    // `n + 1` must NOT be widened first and added as `1i64`: it must wrap in 32-bit `i32` before
    // `Int64.from_int`.
    assert!(
        !dumped.contains("+[i64] ") || !dumped.contains(", 1i64)"),
        "bound `n + 1` must wrap in 32-bit before widening:\n{dumped}"
    );
}

/// PR #1605 review regression: an `@external` function that is NOT declared `pure fn` may have
/// host side effects (such as incrementing a C counter) and must NOT be copied into a fast inner
/// loop, whereas an `@external pure fn` with a scalar signature may be copied.
#[test]
fn impure_scalar_external_is_not_duplicated_into_fast_loop() {
    let impure_src = "
@external(c, \"tick\")
fn tick() -> Int

effect Clock {
  fn nest(a: Array[Float], m: Int) -> Float
}

handler Ticks: Clock {
  fn nest(a: Array[Float], m: Int) -> Float {
    loop go(i: 0, j: 0, s: 0.0) {
      x = tick()
      if j < Array.size(a) {
        go(i, j + 1, s + Float.from_int(x) + at(a, j))
      } else if i < m {
        go(i + 1, 0, s)
      } else {
        s
      }
    }
  }
}
";
    let (m_impure, stats_impure) = looped(impure_src);
    assert_eq!(
        stats_impure.array_loops,
        0,
        "impure @external fn must NOT be copied into a fast array loop:\n{}",
        dump(&m_impure)
    );

    let pure_src = "
@external(c, \"pure_scale\")
pure fn pure_scale(x: Float) -> Float

fn scaled_sum(a: Array[Float], m: Int) -> Float {
  loop go(i: 0, j: 0, s: 0.0) {
    if j < Array.size(a) {
      go(i, j + 1, s + pure_scale(at(a, j)))
    } else if i < m {
      go(i + 1, 0, s)
    } else {
      s
    }
  }
}
";
    let (m_pure, stats_pure) = looped(pure_src);
    assert_eq!(
        stats_pure.array_loops,
        1,
        "`@external pure fn` with scalar signature should still optimize:\n{}",
        dump(&m_pure)
    );
}
