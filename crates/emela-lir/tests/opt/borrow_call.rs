//! Tests for borrow inference (C2a/C2b, PR-026): the per-function borrowed-parameter signature
//! that reference counting carries through its ownership rules, and the flag that runs it in the
//! pipeline (on by default since M3).
//!
//! Programs are lowered (with the Core IR optimisations off, except where a test is about what a
//! fusion leaves), monomorphised, converted and taken to `Stage::StateMachines`; a test then calls
//! `insert_borrow_signature` explicitly, runs `insert_rc` and checks the balance with the verifier.
//! A test of the owned convention builds the module with the flag off; the flag tests run it
//! through `to_heap_with_options`.
//!
//! The signature is a calling-convention fact, not a use. The tests check the three places that
//! must agree: what the pass writes (`Function::borrowed`), what reference counting emits (no
//! `drop` in the callee of a borrowed parameter, no `dup` in the caller of a borrowed argument),
//! and the balance check of the verifier.

use crate::support;

use emela_core::{Builtin, FnType, Roots, Type, TypeId, monomorphize_from, verify_monomorphic};
use emela_lir::opt::analysis::borrow;
use emela_lir::opt::{LirRules, Options};
use emela_lir::{
    Callee, Const, FnBuilder, FnId, Module, Operand, PrimOp, PrimTy, Stage, Stmt, Term, Value,
    convert_closures, dump, explicit_defects, from_core, insert_borrow_signature, insert_rc,
    state_machines, to_heap_with, to_heap_with_options, verify,
};
use support::try_lower_with_opt;

/// Lowers (from `roots`), monomorphizes and converts to the Flow IR (before the Heap IR passes).
fn flow(files: &[(&str, &str)], roots: Roots) -> Module {
    flow_with(files, roots, false)
}

/// [`flow`], with the Core IR optimisations on or off.
fn flow_with(files: &[(&str, &str)], roots: Roots, optimize: bool) -> Module {
    let m = try_lower_with_opt(
        files,
        roots,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        optimize,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let fn_roots: Vec<_> = match roots {
        Roots::All => m.functions.iter().map(|(id, _)| id).collect(),
        _ => m
            .functions
            .iter()
            .filter(|(_, f)| f.exported)
            .map(|(id, _)| id)
            .collect(),
    };
    let (mono, _) = monomorphize_from(&m, &fn_roots);
    if let Err(errors) = verify_monomorphic(&mono) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("not monomorphic:\n{}", lines.join("\n"));
    }
    from_core(mono).unwrap_or_else(|errors| {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("conversion errors:\n{}", lines.join("\n"));
    })
}

/// The module at `Stage::StateMachines`: after closure conversion, explicit defects and the state
/// machines, and before reference counting — the stage borrow inference runs at.
fn staged(src: &str) -> Module {
    to_state_machines(flow(&[("main.emel", src)], Roots::Exported))
}

fn to_state_machines(mut m: Module) -> Module {
    convert_closures(&mut m);
    explicit_defects(&mut m);
    state_machines(&mut m);
    assert_eq!(m.stage, Stage::StateMachines);
    m
}

fn check(m: &Module) {
    if let Err(errors) = verify(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!(
            "the borrow signature left invalid LIR:\n{}",
            lines.join("\n")
        );
    }
}

fn function(m: &Module, name: &str) -> FnId {
    if let Some((id, _)) = m.functions.iter().find(|(_, f)| f.name == name) {
        return id;
    }
    m.functions
        .iter()
        .find(|(_, f)| f.name.starts_with(name))
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("no function `{name}`"))
}

fn has_dup(m: &Module, f: FnId, v: emela_lir::VarId) -> bool {
    m.functions[f]
        .stmts
        .iter()
        .any(|(_, s)| matches!(s, Stmt::Dup(x) if *x == v))
}

fn has_drop(m: &Module, f: FnId, v: emela_lir::VarId) -> bool {
    m.functions[f]
        .stmts
        .iter()
        .any(|(_, s)| matches!(s, Stmt::Drop(x) if *x == v))
}

/// The variable passed at `index` to a direct call of `callee` in `caller`.
fn call_arg(m: &Module, caller: FnId, callee: FnId, index: usize) -> emela_lir::VarId {
    let f = &m.functions[caller];
    for (_, stmt) in f.stmts.iter() {
        let Stmt::Let {
            value:
                Value::Call {
                    callee: Callee::Direct(g),
                    args,
                    ..
                },
            ..
        } = stmt
        else {
            continue;
        };
        if *g == callee {
            let Operand::Var(v) = args[index] else {
                panic!("the argument is a constant");
            };
            return v;
        }
    }
    panic!(
        "no direct call of `{}` in `{}`",
        m.functions[callee].name, f.name
    );
}

/// A read-only parameter is borrowed: the callee does not drop it and the caller does not `dup`
/// the argument. The counted list view is read but not consumed, so the borrow removes counting
/// work (C2). The second run of the pass writes the same signature.
const FIRST: &str = "\
fn first(x: (Int, List[Int])) -> Int {
  (_, xs) = x
  xs match {
    [] -> -1
    [n, ..] -> n
  }
}

fn main() {
  t = (0, [1, 2, 3])
  n = first(t)
  m = first(t)
  dbg(n + m)
}
";

#[test]
fn a_read_only_parameter_is_borrowed() {
    let mut m = staged(FIRST);
    let first = function(&m, "first");
    let main = function(&m, "main");
    let param = m.functions[first].params[0];
    assert!(m.functions[first].borrowed.is_empty(), "no signature yet");

    insert_borrow_signature(&mut m);
    assert_eq!(m.functions[first].borrowed, vec![true]);
    let signature = m.functions[first].borrowed.clone();
    insert_borrow_signature(&mut m);
    assert_eq!(
        m.functions[first].borrowed, signature,
        "a second run writes the same signature"
    );

    let arg = call_arg(&m, main, first, 0);
    insert_rc(&mut m);
    check(&m);
    assert!(
        !has_drop(&m, first, param),
        "the callee must not drop a borrowed parameter"
    );
    assert!(
        !has_dup(&m, main, arg),
        "the caller must not dup a borrowed argument, even when it stays live"
    );
}

/// Without the signature the program keeps the owned convention: the callee drops the parameter
/// and the caller `dup`s the argument that is still live after the first call.
#[test]
fn without_the_signature_the_callee_owns_the_parameter() {
    let mut m = staged(FIRST);
    let first = function(&m, "first");
    let main = function(&m, "main");
    let param = m.functions[first].params[0];
    assert!(m.functions[first].borrowed.is_empty());

    let arg = call_arg(&m, main, first, 0);
    insert_rc(&mut m);
    check(&m);
    assert!(
        has_drop(&m, first, param),
        "the owned convention drops the parameter"
    );
    assert!(
        has_dup(&m, main, arg),
        "the owned convention dups an argument that stays live"
    );
}

/// A parameter that the callee returns leaves the callee: it is not borrowed.
#[test]
fn a_parameter_returned_is_owned() {
    let src = "\
fn id(x: (Int, Int)) -> (Int, Int) { x }

fn main() {
  t = (1, 2)
  u = id(t)
  v = id(t)
  dbg(u)
  dbg(v)
}
";
    let mut m = staged(src);
    let id = function(&m, "id");
    let main = function(&m, "main");
    insert_borrow_signature(&mut m);
    assert!(
        m.functions[id].borrowed.is_empty(),
        "a returned parameter is not borrowed"
    );
    let param = m.functions[id].params[0];
    let arg = call_arg(&m, main, id, 0);
    insert_rc(&mut m);
    check(&m);
    assert!(
        !has_dup(&m, id, param),
        "the callee returns the reference it was given instead of duplicating it"
    );
    assert!(
        !has_drop(&m, id, param),
        "the returned reference leaves with the return value"
    );
    assert!(
        has_dup(&m, main, arg),
        "the caller dups the owned argument that stays live"
    );
}

/// A parameter that the callee stores in a container or captures in a closure leaves the callee:
/// it is not borrowed.
#[test]
fn a_parameter_stored_or_captured_is_owned() {
    let src = "\
enum Box { Box((Int, Int)) }

fn box_it(x: (Int, Int)) -> Box { Box(x) }

fn capture(x: (Int, Int)) -> fn() -> Int {
  || {
    (a, _) = x
    a
  }
}

fn main() {
  b = box_it((1, 2))
  f = capture((3, 4))
  b match { Box(p) -> dbg(p) }
  dbg(f())
}
";
    let mut m = staged(src);
    let box_it = function(&m, "box_it");
    let capture = function(&m, "capture");
    let before: Vec<Vec<bool>> = [box_it, capture]
        .iter()
        .map(|&id| m.functions[id].borrowed.clone())
        .collect();
    assert!(before.iter().all(Vec::is_empty));

    insert_borrow_signature(&mut m);
    assert!(
        m.functions[box_it].borrowed.is_empty(),
        "a stored parameter is not borrowed"
    );
    assert!(
        m.functions[capture].borrowed.is_empty(),
        "a captured parameter is not borrowed"
    );
    insert_rc(&mut m);
    check(&m);
}

/// A function whose value is taken may be called indirectly, and the indirect caller passes owned
/// arguments because the signature is not visible at that call. Its signature is forced empty, even
/// when its body only reads the parameter.
#[test]
fn functions_used_as_values_keep_the_owned_convention() {
    let src = "\
fn first(x: (Int, Int)) -> Int {
  (a, _) = x
  a
}

fn apply(f: fn((Int, Int)) -> Int, p: (Int, Int)) -> Int { f(p) }

fn main() {
  g = first
  dbg(apply(g, (1, 2)))
}
";
    let mut m = staged(src);
    insert_borrow_signature(&mut m);
    let mut targets = Vec::new();
    for (_, f) in m.functions.iter() {
        for (_, s) in f.stmts.iter() {
            if let Stmt::Let {
                value: Value::MakeClosure { function, .. },
                ..
            } = s
            {
                targets.push(*function);
            }
        }
    }
    assert!(!targets.is_empty(), "the value-taken closure has a target");
    for &g in &targets {
        assert!(
            m.functions[g].borrowed.iter().all(|b| !b),
            "`{}` is used as a value and keeps the owned convention",
            m.functions[g].name
        );
    }
    insert_rc(&mut m);
    check(&m);
}

/// An exported function is called by the host with owned arguments, and a `FnRef` takes a
/// function's value. Both are forced to the owned convention; an ordinary read-only function is
/// still marked borrowed. The functions are built by hand so that the test names the exact shape.
#[test]
fn exported_functions_and_functions_taken_as_values_are_forced_owned() {
    let mut core = emela_core::Module::new();
    let ints = core.list(TypeId::INT);
    let pair = core.tuple(vec![TypeId::INT, ints]);
    let fn_ty = core.func(FnType {
        params: vec![pair],
        ret: TypeId::INT,
        fails: false,
        suspends: false,
        ev: false,
        uses: false,
        sets: None,
    });
    let mut m = Module::new(core);

    let read_only = |m: &mut Module, name: &str, exported: bool| {
        let mut b = FnBuilder::new(&m.core, name);
        b.set_ret(TypeId::INT);
        if exported {
            b.set_exported();
        }
        let x = b.param("x", pair);
        let _n = b.assign("n", TypeId::INT, Value::TupleGet { base: x, index: 0 });
        let xs = b.assign("xs", ints, Value::TupleGet { base: x, index: 1 });
        let _empty = b.assign("empty", TypeId::BOOL, Value::ListIsEmpty(xs));
        b.term(Term::Return(vec![Const::Int(0).into()]));
        m.add(b.finish())
    };
    let plain = read_only(&mut m, "plain", false);
    let exported = read_only(&mut m, "exported", true);
    let taken = read_only(&mut m, "taken", false);

    // `taker` takes the value of `taken` (`let g = taken`).
    let mut b = FnBuilder::new(&m.core, "taker");
    b.set_ret(TypeId::INT);
    let p = b.param("p", pair);
    let _g = b.assign("g", fn_ty, Value::FnRef(taken));
    b.term(Term::Return(vec![Const::Int(0).into()]));
    let _ = p;
    m.add(b.finish());

    // The pass runs at `StateMachines`; the hand-built module has no suspensions or closures to
    // make explicit, so the stage is set directly.
    m.stage = Stage::StateMachines;
    insert_borrow_signature(&mut m);
    assert_eq!(
        m.functions[plain].borrowed,
        vec![true],
        "an ordinary read-only parameter is borrowed"
    );
    assert!(
        m.functions[exported].borrowed.is_empty(),
        "an exported function keeps the owned convention"
    );
    assert!(
        m.functions[taken].borrowed.is_empty(),
        "a function whose value is taken keeps the owned convention"
    );
}

const NAPS: &str = "\
effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

handler InstantClock: Clock {
  fn sleep(ms) { ms }
}

fn nap(ms: Int, label: String) -> String uses { Clock } {
  clock <- Clock
  n = clock.sleep(ms)
  \"#{label} #{ms} #{n}\"
}

fn main() {
  with InstantClock { dbg(nap(1, \"a\")) }
}
";

/// A borrowed parameter that a suspension frame saves must be owned by the frame: reference
/// counting `dup`s it at the start of the function and drops it like any other owned variable.
///
/// B6 does not mark a parameter that a frame saves borrowed, and the integration keeps a parameter
/// owned when a caller owns the counted argument of a suspending call (here `main` passes the
/// evidence table to the suspending `nap`). So the test first checks that
/// `insert_borrow_signature` leaves the parameter owned, then installs the signature by hand to
/// exercise the counting rule that a more precise analysis would need.
#[test]
fn a_borrowed_parameter_that_a_frame_saves_is_owned_by_the_frame() {
    let mut m = staged(NAPS);
    let nap = function(&m, "nap");
    let label = m.functions[nap].params[1];
    assert!(
        m.functions[nap].borrowed.is_empty(),
        "no signature before the pass"
    );

    insert_borrow_signature(&mut m);
    assert_ne!(
        m.functions[nap].borrowed.get(1),
        Some(&true),
        "a frame-saved parameter stays owned"
    );

    // The signature a later, more precise analysis could write. (The third parameter is the
    // evidence table; the suspending call from `main` keeps it owned in this configuration.)
    let n = m.functions[nap].params.len();
    m.functions[nap].borrowed.resize(n, false);
    m.functions[nap].borrowed[1] = true;
    insert_rc(&mut m);
    check(&m);
    let body = m.functions[nap].body.expect("nap has a body");
    let first = m.functions[nap].seqs[body].stmts[0];
    assert!(
        matches!(m.functions[nap].stmts[first], Stmt::Dup(v) if v == label),
        "a frame-saved borrowed parameter is dup'd at the start"
    );
    assert!(
        has_drop(&m, nap, label),
        "the frame-owned parameter is dropped like any other owned variable"
    );
}

/// A counted argument keeps the callee's parameter owned when the call may suspend: the caller's
/// frame was built under the owned convention and does not save an argument the call does not
/// consume. `main` owns the evidence table it passes to the suspending `nap`.
#[test]
fn a_suspending_call_keeps_an_owned_argument_owned() {
    let mut m = staged(NAPS);
    let nap = function(&m, "nap");
    insert_borrow_signature(&mut m);
    assert_ne!(
        m.functions[nap].borrowed.get(2),
        Some(&true),
        "a counted argument of a suspending call stays owned"
    );
    insert_rc(&mut m);
    check(&m);
}

/// `size` reads a tuple across a suspension point.
const SIZE: &str = "\
effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

fn size(p: (List[Int], Int)) -> Int uses { Clock } {
  (xs, n) = p
  first = xs match {
    [] -> n
    [x, ..] -> x
  }
  clock <- Clock
  first + clock.sleep(n)
}
";

/// Checks that `size` owns its parameter when `caller` passes it one of its own at a call that may
/// suspend: the frame of that call does not save the argument. Also checks whether `caller` keeps
/// its own borrow (`caller_borrowed`) after C2 clears borrows that save nothing.
fn a_parameter_passed_on_is_owned(caller: &str, caller_borrowed: bool, src: &str) {
    let src = format!("{SIZE}{src}");
    let mut m = to_state_machines(flow(&[("main.emel", &src)], Roots::All));
    let size = function(&m, "size");
    let caller = function(&m, caller);
    let facts = borrow::analyze(&m)
        .known()
        .expect("a well-formed module has borrow facts");
    assert!(
        facts.borrowed_params[&size][0] && facts.borrowed_params[&caller][0],
        "both parameters start borrowed"
    );
    insert_borrow_signature(&mut m);
    assert_eq!(
        m.functions[caller]
            .borrowed
            .first()
            .copied()
            .unwrap_or(false),
        caller_borrowed,
    );
    assert_ne!(m.functions[size].borrowed.first(), Some(&true));
    insert_rc(&mut m);
    check(&m);
}

/// `keep` consumes the only view of `p`, so `p` goes back to the owned convention and `keep` owns
/// the argument of `size`.
#[test]
fn a_parameter_that_goes_back_to_owned_clears_the_suspending_callee() {
    a_parameter_passed_on_is_owned(
        "keep",
        false,
        "
fn keep(p: (List[Int], Int)) -> (List[Int], Int) uses { Clock } {
  (xs, _) = p
  n = size(p)
  (xs, n)
}
",
    );
}

/// Nothing calls `read`, so no caller that owns the value makes `read` own `p`. `p` stays borrowed
/// up to the call of `size`, which must own it all the same.
#[test]
fn a_borrowed_parameter_of_an_uncalled_function_clears_the_suspending_callee() {
    a_parameter_passed_on_is_owned(
        "read",
        true,
        "
fn read(p: (List[Int], Int)) -> Int uses { Clock } {
  (xs, _) = p
  first = xs match {
    [] -> 0
    [x, ..] -> x
  }
  first + size(p)
}
",
    );
}

/// `Array.set` writes the array in place when its actual count is one, so its array argument must
/// stay owned. B6 blocks it and the signature keeps the argument owned.
#[test]
fn array_set_keeps_its_array_argument_owned() {
    let src = "\
import Std.Array.{Array}

fn put(a: Array[Int], v: Int) -> Array[Int] {
  Array.set(a, 0, v)
}

fn main() {
  a = Array.from_list([1, 2])
  b = put(a, 3)
  c = put(b, 4)
  dbg(c)
}
";
    let mut m = staged(src);
    let put = function(&m, "put");
    let facts = borrow::analyze(&m)
        .known()
        .expect("a well-formed module has borrow facts");
    assert_eq!(
        facts.borrowed_params[&put],
        vec![false, false],
        "the array argument is written in place and the value is stored"
    );

    insert_borrow_signature(&mut m);
    assert!(
        m.functions[put].borrowed.is_empty(),
        "the array argument of Array.set is not borrowed"
    );
    insert_rc(&mut m);
    check(&m);
}

/// Builtins that only read an argument (`Array.get`, `Array.size`, `String.length`,
/// `String.contains`) leave the parameter borrowable; whatever signature inference keeps, the
/// counting stays balanced.
#[test]
fn read_only_builtins_keep_their_arguments_borrowable_and_balanced() {
    let src = "\
import Std.Array.{Array}

fn last(a: Array[Int]) -> Option[Int] {
  Array.get(a, Array.size(a) - 1)
}

fn has(s: String, t: String) -> Int {
  if String.contains(s, t) { String.length(s) } else { 0 }
}

fn main() {
  a = Array.from_list([1, 2])
  x = last(a)
  y = last(a)
  s = \"abc\"
  dbg((x, y, a, has(s, \"b\"), has(s, \"z\"), s))
}
";
    let mut m = staged(src);
    let last = function(&m, "last");
    let has = function(&m, "has");
    let facts = borrow::analyze(&m)
        .known()
        .expect("a well-formed module has borrow facts");
    assert_eq!(facts.borrowed_params[&last], vec![true]);
    assert_eq!(facts.borrowed_params[&has], vec![true, true]);

    insert_borrow_signature(&mut m);
    insert_rc(&mut m);
    check(&m);
}

/// A list parameter that the function only reads. A list is a heap reference on both backends, so
/// the call-site `dup` that the flag removes is visible in the emitted code as well as here.
const LIST_FIRST: &str = "\
fn first(xs: List[Int]) -> Int {
  xs match {
    [] -> -1
    [x, ..] -> x
  }
}

fn main() {
  xs = [1, 2, 3]
  a = first(xs)
  b = first(xs)
  dbg(a + b)
}
";

/// The default LIR options with borrow inference on.
fn borrow_options() -> Options {
    Options {
        rules: LirRules {
            borrow: true,
            ..LirRules::default()
        },
    }
}

/// `to_heap_with` is `to_heap_with_options` with the default options: the same Heap IR and the
/// same counters, with borrow inference on (M3).
#[test]
fn the_default_options_match_to_heap_with() {
    let mut plain = flow(&[("main.emel", LIST_FIRST)], Roots::Exported);
    let mut options = flow(&[("main.emel", LIST_FIRST)], Roots::Exported);
    let plain_stats = to_heap_with(&mut plain, true);
    let option_stats = to_heap_with_options(&mut options, true, Options::default());
    assert_eq!(dump(&plain), dump(&options));
    assert_eq!(format!("{plain_stats:?}"), format!("{option_stats:?}"));
    assert!(option_stats.borrow_functions >= 1, "{option_stats:?}");
    assert!(option_stats.borrow_params >= 1, "{option_stats:?}");
    assert!(option_stats.borrow_args >= 1, "{option_stats:?}");
    check(&plain);
}

/// The flag runs the pass in the pipeline: the signature appears, the call site no longer `dup`s
/// the argument, the callee no longer drops the parameter, the counters report it, and the module
/// still passes the balance check.
#[test]
fn the_borrow_flag_turns_the_signature_on_in_the_pipeline() {
    let mut m = flow(&[("main.emel", LIST_FIRST)], Roots::Exported);
    let stats = to_heap_with_options(&mut m, true, borrow_options());
    let first = function(&m, "first");
    let main = function(&m, "main");
    let param = m.functions[first].params[0];
    let arg = call_arg(&m, main, first, 0);
    assert_eq!(m.functions[first].borrowed, vec![true]);
    check(&m);
    assert!(
        !has_drop(&m, first, param),
        "the callee does not drop a borrowed parameter"
    );
    assert!(
        !has_dup(&m, main, arg),
        "the caller does not dup a borrowed argument even though it stays live"
    );
    assert!(stats.borrow_functions >= 1, "{stats:?}");
    assert!(stats.borrow_params >= 1, "{stats:?}");
    assert!(stats.borrow_args >= 1, "{stats:?}");
}

/// The flag does not weaken the ownership rules: a parameter the callee returns or stores keeps
/// the owned convention, so the caller `dup`s the argument and the callee drops or moves it.
#[test]
fn the_borrow_flag_keeps_returned_and_stored_parameters_owned() {
    let src = "\
enum Box { Box((Int, Int)) }

fn id(x: (Int, Int)) -> (Int, Int) { x }

fn store(x: (Int, Int)) -> Box { Box(x) }

fn main() {
  t = (1, 2)
  u = id(t)
  v = id(t)
  b = store((3, 4))
  dbg(u)
  dbg(v)
  b match { Box(p) -> dbg(p) }
}
";
    let mut m = flow(&[("main.emel", src)], Roots::Exported);
    to_heap_with_options(&mut m, true, borrow_options());
    let id = function(&m, "id");
    let store = function(&m, "store");
    let main = function(&m, "main");
    let id_param = m.functions[id].params[0];
    let store_param = m.functions[store].params[0];
    let arg = call_arg(&m, main, id, 0);
    check(&m);
    assert!(
        m.functions[id].borrowed.is_empty(),
        "a returned parameter is owned"
    );
    assert!(
        m.functions[store].borrowed.is_empty(),
        "a stored parameter is owned"
    );
    assert!(
        has_dup(&m, main, arg),
        "the owned call dups the argument that stays live"
    );
    assert!(
        !has_dup(&m, id, id_param),
        "the callee moves the reference it returns"
    );
    assert!(
        !has_dup(&m, store, store_param) && !has_drop(&m, store, store_param),
        "the callee moves the reference it stores into the record"
    );
}

/// C2: a wrapper whose only use of a parameter is as an indirect callee removes no counting work.
/// The B6 facts may borrow `f` (the indirect callee is a read), but the narrowed signature keeps
/// it owned, so the caller passes the closure record and the callee drops it as before.
const APPLY: &str = "\
fn first(x: (Int, List[Int])) -> Int {
  (_, xs) = x
  xs match {
    [] -> -1
    [n, ..] -> n
  }
}

fn apply(f: fn((Int, List[Int])) -> Int, x: (Int, List[Int])) -> Int { f(x) }

fn main() {
  g = first
  dbg(apply(g, (0, [1, 2])))
}
";

#[test]
fn a_parameter_used_only_as_an_indirect_callee_is_owned() {
    let mut m = staged(APPLY);
    let apply = function(&m, "apply");
    let facts = borrow::analyze(&m)
        .known()
        .expect("a well-formed module has borrow facts");
    assert_eq!(
        facts.borrowed_params[&apply].first(),
        Some(&true),
        "the facts still say the indirect callee is a read"
    );

    insert_borrow_signature(&mut m);
    assert!(
        m.functions[apply].borrowed.is_empty(),
        "borrowing the callee value saves no reference operation inside `apply`"
    );
    insert_rc(&mut m);
    check(&m);
}

/// C2: a read-only recursive traversal keeps its borrow. The `rest` view of the parameter is
/// passed at `check`'s borrowed position, so it is not consumed; that view is the counting work
/// the borrow removes, and the fixpoint keeps it.
const CHECK: &str = "\
fn check(xs: List[Int]) -> Int {
  xs match {
    [] -> 0
    [x, ..rest] -> x + check(rest)
  }
}

fn main() {
  xs = [1, 2, 3]
  a = check(xs)
  b = check(xs)
  dbg(a + b)
}
";

#[test]
fn a_read_only_traversal_that_reads_a_view_keeps_its_borrow() {
    let mut m = staged(CHECK);
    let check_fn = function(&m, "check");
    insert_borrow_signature(&mut m);
    assert_eq!(
        m.functions[check_fn].borrowed,
        vec![true],
        "the unconsumed `rest` view is what the borrow saves"
    );
    insert_rc(&mut m);
    check(&m);
}

/// C2: `insert`-style tree descent reads both children and stores them into the new node, so every
/// view of the node parameter is consumed. Borrowing the node therefore moves a drop to the caller
/// without removing a `dup`/`drop` pair; the position is cleared and the owned convention is
/// balanced.
const INSERT: &str = "\
enum Tree {
  Leaf
  Node(left: Tree, value: Int, right: Tree)
}

fn insert(t: Tree, x: Int) -> Tree {
  t match {
    Leaf -> Node(left: Leaf, value: x, right: Leaf)
    Node(left:, value: here, right:) -> if x < here {
      Node(left: insert(left, x), value: here, right:)
    } else {
      Node(left:, value: here, right: insert(right, x))
    }
  }
}

fn depth(t: Tree) -> Int {
  t match {
    Leaf -> 0
    Node(left:, right:, ..) -> 1 + depth(left) + depth(right)
  }
}

fn main() {
  t = Node(left: Leaf, value: 2, right: Leaf)
  u = insert(t, 1)
  v = insert(u, 3)
  dbg(depth(v))
}
";

#[test]
fn a_tree_insert_that_stores_every_view_is_owned() {
    let mut m = staged(INSERT);
    let insert_fn = function(&m, "insert");
    insert_borrow_signature(&mut m);
    assert!(
        m.functions[insert_fn].borrowed.is_empty(),
        "every view of the node is stored, so the borrow removes no counting work"
    );
    insert_rc(&mut m);
    check(&m);
}

/// C2: a caller that passes a value it does not own (here `run` passes `xs`, a counted view of its
/// tuple parameter) would `dup` it for an owned call. `wrap` reads no view out of its parameter (it
/// only passes it on at `check`'s borrowed position), so the callee alone saves nothing, but the
/// caller's `dup`/`drop` pair is what the borrow removes, and the position is kept.
const WRAP_A_VIEW: &str = "\
fn check(xs: List[Int]) -> Int {
  xs match {
    [] -> 0
    [x, ..rest] -> x + check(rest)
  }
}

fn wrap(xs: List[Int]) -> Int { check(xs) + 1 }

fn run(h: (Int, List[Int])) -> Int {
  (_, xs) = h
  wrap(xs)
}

fn main() {
  h = (0, [1, 2, 3])
  dbg(run(h))
  dbg(run(h))
}
";

#[test]
fn a_callee_without_views_passed_a_callers_view_keeps_its_borrow() {
    let mut m = staged(WRAP_A_VIEW);
    let wrap = function(&m, "wrap");
    let run = function(&m, "run");
    let param = m.functions[wrap].params[0];
    insert_borrow_signature(&mut m);
    assert_eq!(
        m.functions[wrap].borrowed,
        vec![true],
        "the caller passes a view it does not own, so the borrow removes its `dup`"
    );
    assert_eq!(
        m.functions[run].borrowed,
        vec![true],
        "`run` keeps its borrow for the view it passes at a borrowed position"
    );
    insert_rc(&mut m);
    check(&m);
    assert!(
        !has_drop(&m, wrap, param),
        "the callee does not drop a borrowed parameter"
    );

    // Through the pipeline, rc cleanup removes the `dup`/`drop` pair around the borrowed call.
    let mut m = flow(&[("main.emel", WRAP_A_VIEW)], Roots::Exported);
    to_heap_with_options(&mut m, true, borrow_options());
    check(&m);
    let wrap = function(&m, "wrap");
    let run = function(&m, "run");
    let arg = call_arg(&m, run, wrap, 0);
    assert!(
        !has_dup(&m, run, arg),
        "the caller does not dup the view it passes at a borrowed position:\n{}",
        dump(&m)
    );
}

/// C2: the same callee called only with an owned temporary. No caller would `dup` the argument
/// and the callee reads no view out of the parameter, so the borrow only moves a drop and the
/// position is cleared.
const WRAP_A_TEMPORARY: &str = "\
fn check(xs: List[Int]) -> Int {
  xs match {
    [] -> 0
    [x, ..rest] -> x + check(rest)
  }
}

fn wrap(xs: List[Int]) -> Int { check(xs) + 1 }

fn main() {
  dbg(wrap([1, 2, 3]))
}
";

#[test]
fn a_callee_without_views_passed_only_owned_temporaries_is_owned() {
    let mut m = staged(WRAP_A_TEMPORARY);
    let wrap = function(&m, "wrap");
    let check_fn = function(&m, "check");
    insert_borrow_signature(&mut m);
    assert!(
        m.functions[wrap].borrowed.is_empty(),
        "no caller passes a value it does not own, so the borrow removes no `dup`"
    );
    assert_eq!(
        m.functions[check_fn].borrowed,
        vec![true],
        "`check` still keeps its borrow for its own unconsumed view"
    );
    insert_rc(&mut m);
    check(&m);
}

/// C2: a caller that passes a view it does not own does not justify borrowing a callee that reads
/// views out of the parameter and stores every one. Under the owned convention Perceus can reuse
/// the node in place, which the caller's `dup` does not outweigh.
#[test]
fn a_tree_insert_passed_a_callers_view_stays_owned() {
    let src = format!(
        "{}\nfn grow(p: (Int, Tree)) -> Tree {{\n  (_, t) = p\n  insert(t, 5)\n}}\n",
        INSERT.replace("dbg(depth(v))", "dbg(depth(v))\n  dbg(depth(grow((0, v))))")
    );
    let mut m = staged(&src);
    let insert_fn = function(&m, "insert");
    let grow = function(&m, "grow");
    insert_borrow_signature(&mut m);
    assert!(
        m.functions[insert_fn].borrowed.is_empty(),
        "every view of the node is stored, so a caller's `dup` does not justify the borrow"
    );
    let arg = call_arg(&m, grow, insert_fn, 0);
    insert_rc(&mut m);
    check(&m);
    assert!(
        has_dup(&m, grow, arg),
        "`grow` dups the view it passes at the owned position"
    );
}

/// The program with the Core IR optimisations on. They fuse a `match` on `Array.get` into a bounds
/// test and a load behind it (`ArrayLoadUnchecked`).
fn fused(src: &str) -> Module {
    flow_with(&[("main.emel", src)], Roots::Exported, true)
}

/// The position of the parameter that the function reads with a load behind a bounds test.
fn loaded_param(m: &Module, f: FnId) -> usize {
    let f = &m.functions[f];
    let array = f.stmts.iter().find_map(|(_, s)| match s {
        Stmt::Let {
            value:
                Value::Builtin {
                    op: Builtin::ArrayLoadUnchecked,
                    args,
                },
            ..
        } => match args[0] {
            Operand::Var(v) => Some(v),
            Operand::Const(_) => None,
        },
        _ => None,
    });
    let array = array.unwrap_or_else(|| panic!("`{}` has no such load", f.name));
    f.params
        .iter()
        .position(|&p| p == array)
        .unwrap_or_else(|| panic!("`{}` loads from no parameter", f.name))
}

/// `total` only reads its array, behind the bounds test of a `match` on `Array.get`.
const TOTAL: &str = "\
import Std.Array.{Array}

fn total(a: Array[Float], n: Int) -> Float {
  loop go(i: 0, s: 0.0) {
    if i == n {
      s
    } else {
      x = Array.get(a, i) match {
        Some(x) -> x
        None -> 0.0
      }
      go(i + 1, s + x)
    }
  }
}
";

/// The closure passes the array it captures, a view it does not own. `total` reads no view out of
/// the array (an element that is a reference is owned once more), so what the borrow removes is the
/// `dup` of each call in the closure.
#[test]
fn an_array_read_behind_a_fused_bounds_test_is_borrowed() {
    let src = format!(
        "{TOTAL}
fn main() {{
  a = Array.from_list([1.0, 2.0])
  dbg(Array.from_list(List.map(List.range(0, 3), |n| total(a, n) + total(a, n + 1))))
  dbg(a)
}}
"
    );
    let mut m = to_state_machines(fused(&src));
    let total = function(&m, "total");
    let index = loaded_param(&m, total);
    insert_borrow_signature(&mut m);
    assert_eq!(
        m.functions[total].borrowed.get(index),
        Some(&true),
        "{}",
        dump(&m)
    );
    insert_rc(&mut m);
    check(&m);
    assert!(
        !has_drop(&m, total, m.functions[total].params[index]),
        "the callee does not drop a borrowed parameter:\n{}",
        dump(&m)
    );

    // Through the pipeline, the closure counts no reference to the array.
    let mut m = fused(&src);
    let stats = to_heap_with_options(&mut m, true, borrow_options());
    check(&m);
    assert_eq!(stats.borrow_args, 2, "{stats:?}\n{}", dump(&m));
    let total = function(&m, "total");
    let closure = function(&m, "main$closure");
    let arg = call_arg(&m, closure, total, loaded_param(&m, total));
    assert!(!has_dup(&m, closure, arg), "{}", dump(&m));
    assert!(!has_drop(&m, closure, arg), "{}", dump(&m));
}

/// The same reads in a function that also gives the array back: the caller cannot keep the only
/// reference, so the parameter stays owned and the closure `dup`s what it passes.
#[test]
fn an_array_read_behind_a_fused_bounds_test_and_given_back_is_owned() {
    let src = format!(
        "{}
fn main() {{
  a = Array.from_list([1.0, 2.0])
  dbg(Array.from_list(List.map(List.range(0, 3), |n| total(a, n))))
  dbg(a)
}}
",
        TOTAL
            .replace("-> Float {", "-> (Float, Array[Float]) {")
            .replace("      s\n", "      (s, a)\n")
    );
    let mut m = fused(&src);
    to_heap_with_options(&mut m, true, borrow_options());
    check(&m);
    let total = function(&m, "total");
    let index = loaded_param(&m, total);
    assert_ne!(
        m.functions[total].borrowed.get(index),
        Some(&true),
        "{}",
        dump(&m)
    );
    let closure = function(&m, "main$closure");
    let arg = call_arg(&m, closure, total, index);
    assert!(has_dup(&m, closure, arg), "{}", dump(&m));
}

/// The facts allow the borrow, but every caller passes an array it owns and does not use again: the
/// borrow would only move the `drop`, so the parameter stays owned.
#[test]
fn an_array_read_behind_a_fused_bounds_test_and_passed_only_by_its_owner_is_owned() {
    let src = format!(
        "{TOTAL}
fn main() {{
  a = Array.from_list(List.map(List.range(0, 3), |i| Float.from_int(i)))
  dbg(total(a, 3))
}}
"
    );
    let mut m = to_state_machines(fused(&src));
    let total = function(&m, "total");
    let index = loaded_param(&m, total);
    let facts = borrow::analyze(&m)
        .known()
        .expect("a well-formed module has borrow facts");
    assert!(facts.borrowed_params[&total][index], "{}", dump(&m));
    insert_borrow_signature(&mut m);
    assert!(m.functions[total].borrowed.is_empty(), "{}", dump(&m));
    insert_rc(&mut m);
    check(&m);
}

/// `f` owns `p` because of its loop, so `g`, the last to use `p`, must take it: the frame of `f`
/// does not save it across the call.
#[test]
fn a_parameter_owned_for_a_loop_is_given_to_a_suspending_callee() {
    let source = "\
import Std.Array.{Array}

effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

pub fn f(p: (Array[Int], Int)) -> Int uses { Clock } {
  (a, n) = p
  filled = Array.fold(Array.repeat(0, n), a, |a, i| Array.set(a, i, n))
  Array.size(filled) + g(p, n)
}

fn g(p: (Array[Int], Int), i: Int) -> Int uses { Clock } {
  if i > 0 {
    g(p, i - 1)
  } else {
    (a, n) = p
    clock <- Clock
    clock.sleep(Array.size(a) + n)
  }
}

fn main() { dbg(1) }
";
    let mut m = to_state_machines(flow_with(&[("main.emel", source)], Roots::Public, true));
    let [f, g] = ["f", "g"].map(|name| function(&m, name));
    // Neither a caller nor the host decides how `f` gets `p`.
    m.functions[f].exported = false;
    let facts = borrow::analyze(&m).known().unwrap();
    for f in [f, g] {
        assert!(facts.borrowed_params[&f][0], "{}", dump(&m));
    }
    insert_borrow_signature(&mut m);
    for f in [f, g] {
        assert_ne!(m.functions[f].borrowed.first(), Some(&true), "{}", dump(&m));
    }
    insert_rc(&mut m);
    check(&m);
}

/// Both functions start a loop that writes the array of their parameter in place, which it can do
/// only if nothing else holds the array. The second one also reads the other field, a view that is
/// not consumed, in every iteration. Both own the parameter.
#[test]
fn a_parameter_with_a_view_that_starts_a_loop_is_owned() {
    let mut core = emela_core::Module::new();
    let array = core.intern(Type::Array(TypeId::INT));
    let with_size = core.tuple(vec![array, TypeId::INT]);
    let with_array = core.tuple(vec![array, array]);
    let mut m = Module::new(core);
    let fill = |m: &mut Module, name: &str, ty: TypeId| {
        let mut b = FnBuilder::new(&m.core, name);
        b.set_ret(array);
        let p = b.param("p", ty);
        let field = |index| Value::TupleGet { base: p, index };
        let from = b.assign("from", array, field(0));
        let other = if ty == with_array { array } else { TypeId::INT };
        let other = b.assign("other", other, field(1));
        let out = b.var("out", array);
        let [a, i] = [b.var("a", array), b.var("i", TypeId::INT)];
        let inits = vec![(a, from.into()), (i, Const::Int(0).into())];
        b.loop_(Some(out), inits, |b| {
            let size = if ty == with_array {
                let op = Builtin::ArraySize;
                let args = vec![other.into()];
                b.assign("size", TypeId::INT, Value::Builtin { op, args })
            } else {
                other
            };
            let on_i = |op, rhs| Value::Prim {
                op,
                ty: PrimTy::I32,
                args: vec![i.into(), rhs],
            };
            let more = b.assign("more", TypeId::BOOL, on_i(PrimOp::Lt, size.into()));
            let write = |b: &mut FnBuilder<'_>| {
                let landing = b.seq(|b| b.term(Term::Unwind));
                let set = b.var("set", array);
                b.stmt(Stmt::Let {
                    dst: Some(set),
                    dsts: Vec::new(),
                    value: Value::Builtin {
                        op: Builtin::ArraySet,
                        args: vec![a.into(), i.into(), i.into()],
                    },
                    on_defect: Some(landing),
                    on_suspend: None,
                });
                let step = on_i(PrimOp::Add, Const::Int(1).into());
                let next = b.assign("next", TypeId::INT, step);
                b.term(Term::Recur(vec![set.into(), next.into()]));
            };
            b.if_(None, more, write, |b| b.term(Term::Yield(None)));
            b.term(Term::Yield(Some(a.into())));
        });
        b.term(Term::Return(vec![out.into()]));
        let mut f = b.finish();
        f.defects = true;
        m.add(f)
    };
    let owned = [
        fill(&mut m, "fill", with_size),
        fill(&mut m, "fill_as_long", with_array),
    ];
    m.stage = Stage::StateMachines;
    check(&m);
    let facts = borrow::analyze(&m).known().unwrap();
    for f in owned {
        assert_eq!(facts.borrowed_params[&f], [true], "{}", dump(&m));
    }
    insert_borrow_signature(&mut m);
    for f in owned {
        assert!(m.functions[f].borrowed.is_empty(), "{}", dump(&m));
    }
    insert_rc(&mut m);
    check(&m);
}

/// The same shape from a source: the Core IR takes the parameter of `squares` apart before its
/// loop, and what is left of the parameter is only read.
#[test]
fn a_product_taken_apart_before_a_loop_is_owned() {
    let mut m = to_state_machines(fused(
        "\
import Std.Array.{Array}

fn squares(at: (Array[Int], Int)) -> Array[Int] {
  (a, i) = at
  if i < Array.size(a) { squares((Array.set(a, i, i * i), i + 1)) } else { a }
}

fn main() {
  dbg(List.map([3, 4], |n| squares((Array.repeat(0, n), 0))))
}
",
    ));
    let squares = function(&m, "squares");
    let facts = borrow::analyze(&m).known().unwrap();
    assert_eq!(facts.borrowed_params[&squares], [true], "{}", dump(&m));
    insert_borrow_signature(&mut m);
    assert!(m.functions[squares].borrowed.is_empty(), "{}", dump(&m));
    insert_rc(&mut m);
    check(&m);
}

/// CodeRabbit #3: when an outer loop builds `xs` inside its body and uses `xs` ONLY as an inner
/// `ListTail` loop's initial value, `xs` is redefined on every outer iteration and is NOT live
/// after the inner loop. The inner loop must NOT borrow `xs`, preserving destructive owned
/// traversal. By contrast, when `xs` is defined outside the outer loop, `xs` IS live across the
/// outer back-edge and the inner loop borrows it.
#[test]
fn outer_loop_local_list_passed_only_to_inner_loop_is_not_borrowed() {
    let mut core = emela_core::Module::new();
    let list_int = core.intern(Type::List(TypeId::INT));
    let mut m = Module::new(core);

    // Helper: builds a function containing an outer loop with an inner ListTail sum loop.
    // - `local_xs`: `xs` is constructed inside the outer loop body and only passed to the inner
    //   loop -> `xs` is dead after the inner loop -> inner loop var must NOT be borrowed.
    // - `outer_xs`: `xs` is constructed before the outer loop and passed to the inner loop on every
    //   outer iteration -> `xs` IS live across the outer back-edge -> inner loop var IS borrowed.
    // - `rebound_xs`: `xs` is an outer loop var passed to the inner loop, and outer `recur`
    //   rebinds it to a newly constructed list -> `xs` is dead after the inner loop -> NOT borrowed.
    let build = |m: &mut Module, name: &str, mode: u8| -> (FnId, emela_lir::VarId) {
        let mut b = FnBuilder::new(&m.core, name);
        b.set_ret(TypeId::INT);
        let n = b.param("n", TypeId::INT);
        let pre_xs = if mode == 1 || mode == 2 {
            Some(b.assign(
                "pre_xs",
                list_int,
                Value::List {
                    elems: vec![Const::Int(1).into(), Const::Int(2).into()],
                    tail: None,
                },
            ))
        } else {
            None
        };
        let out = b.var("out", TypeId::INT);
        let k = b.var("k", TypeId::INT);
        let acc = b.var("acc", TypeId::INT);
        let outer_xs_var = (mode == 2).then(|| b.var("outer_xs", list_int));
        let inner_cur = b.var("cur", list_int);

        let mut outer_inits = vec![(k, Const::Int(0).into()), (acc, Const::Int(0).into())];
        if let Some(ox) = outer_xs_var {
            outer_inits.push((ox, pre_xs.unwrap().into()));
        }
        b.loop_(Some(out), outer_inits, |b| {
            let xs = match mode {
                0 => b.assign(
                    "xs",
                    list_int,
                    Value::List {
                        elems: vec![k.into(), Const::Int(2).into()],
                        tail: None,
                    },
                ),
                1 => pre_xs.unwrap(),
                _ => outer_xs_var.unwrap(),
            };
            let inner_out = b.var("inner_out", TypeId::INT);
            let s = b.var("s", TypeId::INT);
            b.loop_(
                Some(inner_out),
                vec![(inner_cur, xs.into()), (s, Const::Int(0).into())],
                |b| {
                    let empty = b.assign("empty", TypeId::BOOL, Value::ListIsEmpty(inner_cur));
                    let step_res = b.var("step_res", TypeId::INT);
                    b.if_(
                        Some(step_res),
                        empty,
                        |b| b.term(Term::Yield(Some(s.into()))),
                        |b| {
                            let h = b.assign("h", TypeId::INT, Value::ListHead(inner_cur));
                            let t = b.assign("t", list_int, Value::ListTail(inner_cur));
                            let ns = b.assign(
                                "ns",
                                TypeId::INT,
                                Value::Prim {
                                    op: PrimOp::Add,
                                    ty: PrimTy::I32,
                                    args: vec![s.into(), h.into()],
                                },
                            );
                            b.term(Term::Recur(vec![t.into(), ns.into()]));
                        },
                    );
                    b.term(Term::Yield(Some(step_res.into())));
                },
            );
            let next_acc = b.assign(
                "next_acc",
                TypeId::INT,
                Value::Prim {
                    op: PrimOp::Add,
                    ty: PrimTy::I32,
                    args: vec![acc.into(), inner_out.into()],
                },
            );
            let more = b.assign(
                "more",
                TypeId::BOOL,
                Value::Prim {
                    op: PrimOp::Lt,
                    ty: PrimTy::I32,
                    args: vec![k.into(), n.into()],
                },
            );
            let loop_res = b.var("loop_res", TypeId::INT);
            b.if_(
                Some(loop_res),
                more,
                |b| {
                    let next_k = b.assign(
                        "next_k",
                        TypeId::INT,
                        Value::Prim {
                            op: PrimOp::Add,
                            ty: PrimTy::I32,
                            args: vec![k.into(), Const::Int(1).into()],
                        },
                    );
                    let mut recur_args = vec![next_k.into(), next_acc.into()];
                    if mode == 2 {
                        let fresh = b.assign(
                            "fresh_xs",
                            list_int,
                            Value::List {
                                elems: vec![next_k.into()],
                                tail: None,
                            },
                        );
                        recur_args.push(fresh.into());
                    }
                    b.term(Term::Recur(recur_args));
                },
                |b| b.term(Term::Yield(Some(next_acc.into()))),
            );
            b.term(Term::Yield(Some(loop_res.into())));
        });
        b.term(Term::Return(vec![out.into()]));
        let fid = m.add(b.finish());
        (fid, inner_cur)
    };

    let (local_fn, local_cur) = build(&mut m, "local_xs", 0);
    let (outer_fn, outer_cur) = build(&mut m, "outer_xs", 1);
    let (rebound_fn, rebound_cur) = build(&mut m, "rebound_xs", 2);
    m.stage = Stage::StateMachines;
    check(&m);

    insert_borrow_signature(&mut m);
    assert!(
        !m.functions[local_fn]
            .borrowed_loop_vars
            .contains(&local_cur),
        "inner loop must NOT borrow a list constructed inside the outer loop:\n{}",
        dump(&m)
    );
    assert!(
        m.functions[outer_fn]
            .borrowed_loop_vars
            .contains(&outer_cur),
        "inner loop SHOULD borrow a list defined outside the outer loop:\n{}",
        dump(&m)
    );
    assert!(
        !m.functions[rebound_fn]
            .borrowed_loop_vars
            .contains(&rebound_cur),
        "inner loop must NOT borrow an outer loop var that is rebound without being read:\n{}",
        dump(&m)
    );

    insert_rc(&mut m);
    check(&m);
}
