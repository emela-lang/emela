//! Tests of the removal of the code for values that nothing makes (`emela_core::opt::unmade`), on
//! the monomorphic module a build makes.
//!
//! The observable behaviour is checked on every target by the corpus: each of its programs that
//! waits goes through this pass.
//!
//! The code that a test asks about has a number of its own in it.

use crate::support;

use emela_core::opt::Stats;
use emela_core::{Builtin, Expr, FnId, Module, Scheduler, dump};
use support::lower_files_mono_with_stats;

/// An effect with an operation that the host completes later, so a program that calls it has the
/// scheduler, and one that it completes at once.
const HOST: &str = "\
@external(c, \"./host.c\", \"test_wait\")
suspend fn host_wait() -> Int

@external(c, \"./host.c\", \"test_find\")
fn host_find() -> Int

effect Host {
  suspend fn wait() -> Int
  fn find() -> Option[Int]
}

handler TestHost: Host {
  fn wait() { host_wait() }
  fn find() {
    n = host_find()
    if n < 0 { None } else { Some(n) }
  }
}
";

/// Lowers `decls` with a `main` that runs `body` with a `Host`.
fn lower(decls: &str, body: &str) -> (Module, Stats) {
    let (imports, decls): (Vec<_>, Vec<_>) =
        (decls.lines()).partition(|l| l.starts_with("import "));
    let src = format!(
        "{}\n{HOST}\n{}\nfn main() -> () uses {{ Async }} {{\n  with TestHost {{\n{body}\n  }}\n  ()\n}}\n",
        imports.join("\n"),
        decls.join("\n"),
    );
    lower_files_mono_with_stats(&[("main.emel", &src)], "c", true)
}

fn has(m: &Module, code: &str) -> bool {
    dump(m).contains(code)
}

const SHAPES: &str = "\
enum Shape {
  Circle(Int)
  Square(Int)
  Line(Int)
}

fn size(s: Shape) -> Int {
  s match {
    Circle(r) -> r * 10001
    Square(a) -> a * 10002
    Line(l)   -> l * 10003
  }
}
";

/// The arm of a constructor that the program does not apply goes, the others stay.
#[test]
fn an_arm_for_a_constructor_that_nothing_applies_goes() {
    let (m, stats) = lower(
        SHAPES,
        "\
    host <- Host
    n = host.wait()
    dbg(size(if n > 1 { Circle(n) } else { Square(n) }))",
    );
    assert!(m.scheduler.is_some());
    assert!(stats.unmade > 0);
    assert!(has(&m, "10001"));
    assert!(has(&m, "10002"));
    assert!(!has(&m, "10003"));
}

/// A non-returning right operand does not make the continuation unreachable.
/// Both operators can skip that operand and deliver a boolean.
#[test]
fn short_circuiting_keeps_the_continuation() {
    let (m, _) = lower(
        "",
        "\
    host <- Host
    n = host.wait()
    dbg(n >= 0 || panic(\"negative\"))
    dbg(n == 1 && panic(\"one\"))
    dbg(n * 10001)",
    );
    assert!(m.scheduler.is_some());
    assert!(has(&m, "negative"));
    assert!(has(&m, "\"one\""));
    assert!(has(&m, "10001"));
}

/// The same program without a wait has no scheduler, and the pass does not run.
#[test]
fn a_program_that_does_not_wait_stays() {
    let (m, stats) = lower(
        SHAPES,
        "\
    host <- Host
    n = Option.or(host.find(), 3)
    dbg(size(if n > 1 { Circle(n) } else { Square(n) }))",
    );
    assert!(m.scheduler.is_none());
    assert_eq!(stats.unmade, 0);
    assert!(has(&m, "10003"));
}

/// The scheduler handles tasks and waits for a time, for the programs that have them.
#[test]
fn the_code_for_a_wait_that_the_program_does_not_make_goes() {
    // The map of the waits for a time, and the end of a task.
    let handles = |m: &Module| {
        [
            "Std.Map.balance[(Int64, Int),",
            "Rootstock.Scheduler.task_ended",
        ]
        .map(|name| (m.functions.iter()).any(|(_, f)| f.name.starts_with(name)))
    };
    let (host, _) = lower(
        "",
        "    host <- Host
    dbg(host.wait())",
    );
    assert!(host.scheduler.is_some());
    assert_eq!(handles(&host), [false, false]);
    let (time, _) = lower(
        "\
import Std.Clock.{Clock, TestClock}
import Std.Instant.{Instant}
import Std.State.{State}",
        "\
    start = Instant.from_unix_milliseconds(Int64.from_int(0))
    with (State(start), TestClock) {
      clock <- Clock
      clock.sleep(5)
    }",
    );
    assert_eq!(handles(&time), [true, false]);
    let (task, _) = lower(
        "import Std.Task.{Task}",
        "    host <- Host
    dbg(Task.both(|| host.wait(), || 1))",
    );
    assert_eq!(handles(&task), [false, true]);
}

/// The functions of the scheduler that the target calls and that have code. The others end in a
/// defect.
fn called(m: &Module) -> Vec<&'static str> {
    let scheduler = m.scheduler.as_ref().expect("a program with the scheduler");
    let has_code = |f: FnId| {
        !matches!(
            m.functions[f].body,
            Expr::Builtin {
                op: Builtin::Panic,
                ..
            }
        )
    };
    (Scheduler::NAMES.into_iter().zip(scheduler.functions()))
        .filter(|&(_, f)| has_code(f))
        .map(|(name, _)| name)
        .collect()
}

const LAUNCH: [&str; 5] = ["start", "stalled", "crash", "crashed", "interrupt_launch"];

/// A launch that waits for the host has no code for releases.
#[test]
fn the_code_for_a_release_goes_from_a_program_without_one() {
    let (m, _) = lower(
        "",
        "    host <- Host
    dbg(host.wait())",
    );
    assert_eq!(called(&m)[..5], LAUNCH);
    assert_eq!(
        called(&m)[5..],
        ["is_interrupting", "checkpoint", "host_wait"]
    );
    let notes = |m: &Module| {
        (m.functions.iter()).any(|(_, f)| f.name == "Rootstock.Scheduler.note_release")
    };
    assert!(!notes(&m));

    let opened = |release: &str| {
        lower(
            &format!(
                "\
effect Get {{
  fn get() -> Int
}}

handler Open: Get {{
  init {{ Self }}
  release {{
    {release}
  }}
  fn get() {{ 1 }}
}}
"
            ),
            "\
    with Open() {
      get <- Get
      host <- Host
      dbg(host.wait() + get.get())
    }",
        )
        .0
    };
    let m = opened("dbg(2)\n    ()");
    assert_eq!(called(&m)[..5], LAUNCH);
    assert_eq!(
        called(&m)[5..],
        [
            "is_interrupting",
            "checkpoint",
            "host_wait",
            "release_failed"
        ]
    );
    assert!(notes(&m));

    // It is not interrupted while it waits, so the target tells the scheduler when it begins and ends.
    let m = opened("host <- Host\n    dbg(host.wait())\n    ()");
    assert_eq!(called(&m), Scheduler::NAMES);
}

/// The scheduler waits for the host only in a program that calls it. A call of a `suspend fn`
/// operation comes after a suspension point, also when the program has all of its handlers.
#[test]
fn the_code_for_a_call_of_the_host_goes_from_a_program_without_one() {
    let (m, _) = lower(
        "\
effect Later {
  suspend fn get() -> Int
}

handler One: Later {
  fn get() { 1 }
}

handler Two: Later {
  fn get() { 2 }
}

fn picked(first: Bool, a: use Later, b: use Later) -> Int uses { Async } {
  l = if first { a } else { b }
  l.get()
}
",
        "\
    host <- Host
    first = Option.is_some(host.find())
    with One {
      with a = Later {
        with Two {
          with b = Later { dbg(picked(first, a, b)) }
        }
      }
    }",
    );
    assert_eq!(called(&m)[..5], LAUNCH);
    assert_eq!(called(&m)[5..], ["is_interrupting", "checkpoint"]);
}

/// A constructor that only its own arm applies is never applied.
#[test]
fn a_constructor_applied_only_in_its_own_arm_is_not_made() {
    let (m, _) = lower(
        "\
enum Chain {
  End(Int)
  Link(Int, Chain)
}

fn grow(c: Chain, n: Int) -> Chain {
  c match {
    End(x)        -> if n == 0 { End(x) } else { grow(End(x + 10001), n - 1) }
    Link(x, rest) -> Link(x * 10002, grow(Link(x, rest), n - 1))
  }
}
",
        "\
    host <- Host
    n = host.wait()
    grow(End(n), n) match {
      End(x)     -> dbg(x)
      Link(x, _) -> dbg(x * 10003)
    }",
    );
    assert!(has(&m, "10001"));
    assert!(!has(&m, "10002"));
    assert!(!has(&m, "10003"));
}

/// Without a value of the type of its parameter, a function value is not called, and what only its
/// body calls goes too.
#[test]
fn a_body_that_gets_a_value_that_nothing_makes_goes() {
    let program = |shapes: &str| {
        lower(
            SHAPES,
            &format!(
                "\
    host <- Host
    n = host.wait()
    dbg(List.map(if n > 1 {{ [] }} else {{ {shapes} }}, |s| size(s) + 10004))"
            ),
        )
    };
    let (m, _) = program("[Line(n), Line(1)]");
    assert!(has(&m, "10004"));
    assert!(has(&m, "10003"));
    let (m, _) = program("[]");
    assert!(!has(&m, "10004"));
    assert!(!has(&m, "10003"));
}

/// The host makes values of the types in the signature of an external function, and a builtin makes
/// an `Option`.
#[test]
fn the_values_of_the_target_count() {
    let (m, _) = lower(
        "",
        "\
    host <- Host
    n = host.wait()
    dbg(host.find() match {
      Some(x) -> x * 10001
      None    -> 10002
    })
    dbg(Int.checked_add(n, 1) match {
      Some(x) -> x * 10003
      None    -> 10004
    })",
    );
    for number in ["10001", "10002", "10003", "10004"] {
        assert!(has(&m, number), "{number}");
    }
}

/// Constructors are told apart by the type they are applied at.
#[test]
fn a_constructor_counts_for_its_own_instance() {
    let (m, _) = lower(
        "\
enum Tree[A] {
  Leaf
  Node(Tree[A], A, Tree[A])
}

fn sum[A](t: Tree[A], each: fn(A) -> Int) -> Int {
  t match {
    Leaf              -> 0
    Node(low, x, high) -> sum(low, each) + each(x) + sum(high, each)
  }
}
",
        "\
    host <- Host
    n = host.wait()
    dbg(sum(if n > 1 { Leaf } else { Node(Leaf, n, Leaf) }, |x| x * 10001))
    dbg(sum(if n > 1 { Leaf } else { dbg(Leaf) }, |x: Bool| if x { 10002 } else { 1 }))",
    );
    assert!(has(&m, "10001"));
    assert!(!has(&m, "10002"));
}

/// A type has a value if one can be made in finitely many steps, whichever of the types that hold
/// each other is looked at first. Each `Mine` is made by a function that only the arm for the one
/// before calls, so the pass finds `size` last, when nothing makes it look again.
#[test]
fn types_that_hold_each_other_have_values() {
    let last = "size(Pair(Even(Odd(Zero)), Odd(Zero)), n)".to_owned();
    let calls = ["Int", "Bool", "String", "Float", "Int64", "UInt8"]
        .iter()
        .fold(last, |next, ty| {
            format!("{{\n  t: Turn[{ty}] = turn(n)\n  t match {{\n    Mine -> {next}\n    Yours -> n\n  }}\n}}")
        });
    let (m, _) = lower(
        "\
enum Even {
  Even(Odd)
  Zero
}

enum Odd { Odd(Even) }

enum Pair { Pair(Even, Odd) }

fn size(p: Pair, n: Int) -> Int {
  if n == 0 { p match { Pair(_, _) -> 10001 } } else { size(p, n - 1) + 1 }
}

enum Turn[A] {
  Mine
  Yours
}

fn turn[A](n: Int) -> Turn[A] {
  if n == 0 { Mine } else { turn(n - 1) match {
    Mine  -> Yours
    Yours -> Mine
  } }
}
",
        &format!("    host <- Host\n    n = host.wait()\n    dbg({calls})"),
    );
    assert!(has(&m, "10001"));
}

/// A type that holds itself with larger arguments in two ways leads to exponentially many types,
/// and so do the ways between the instances of a type that shifts its arguments. The pass looks at
/// few of them.
#[test]
fn a_type_that_leads_to_many_types_takes_no_time() {
    let (m, _) = lower(
        "\
enum Tree[A] {
  Branch(Tree[List[A]], Tree[Option[A]])
  Leaf(A)
}

fn count[A](t: Tree[A]) -> Int {
  t match {
    Branch(_, _) -> 10001
    Leaf(_)      -> 10002
  }
}
",
        "\
    host <- Host
    n = host.wait()
    add = |x: Int| x + n
    dbg(count(Branch(Leaf([add]), Leaf(Some(add)))))",
    );
    assert!(has(&m, "10001"));

    let (m, _) = lower(
        "\
enum Shift[A, B, C] {
  One(Shift[B, C, Never])
  Two(Shift[B, C, (Never, Int)])
  Three(Shift[B, C, (Never, Bool)])
  Four(Shift[B, C, (Never, Float)])
  End(A)
}

fn one[A, B, C](s: Shift[B, C, Never]) -> Shift[A, B, C] { One(s) }

fn two[A, B, C](s: Shift[B, C, (Never, Int)]) -> Shift[A, B, C] { Two(s) }

fn three[A, B, C](s: Shift[B, C, (Never, Bool)]) -> Shift[A, B, C] { Three(s) }

fn four[A, B, C](s: Shift[B, C, (Never, Float)]) -> Shift[A, B, C] { Four(s) }

fn size[A, B, C](s: Shift[A, B, C]) -> Int {
  s match {
    End(_) -> 10001
    _      -> 10002
  }
}

fn none(s: Shift[Never, Never, Never]) -> Int { size(s) + 10003 }
",
        "\
    host <- Host
    n = host.wait()
    dbg([one(End(n)), two(End(n)), three(End(n)), four(End(n))].map(|s| size(s)))
    dbg(List.map([], none))",
    );
    assert!(has(&m, "10001"));
    assert!(!has(&m, "10003"));
}

/// Instances of a type that differ only in types that nothing is made at have values alike, and the
/// pass looks at one of them. So a type may lead to the next instance of itself through many tuples,
/// have an argument twice in the next one, or lead to 2^12 others.
#[test]
fn many_instances_of_a_type_count_as_one() {
    let deep = (0..60).fold("Deep[List[A]]".to_owned(), |ty, _| format!("({ty}, Int)"));
    let tiers: String = (0..12)
        .map(|i| {
            let next = i + 1;
            format!(
                "enum Tier{i}[A] {{\n  Left{i}(Tier{next}[(A, Int)])\n  Right{i}(Tier{next}[(A, Bool)])\n}}\n\n"
            )
        })
        .collect();
    let tier = |side: &str, more: &str| {
        let held = (0..12).fold("add".to_owned(), |held, _| format!("({held}, {more})"));
        (0..12)
            .rev()
            .fold(format!("End({held})"), |t, i| format!("{side}{i}({t})"))
    };
    let (left, right) = (tier("Left", "n"), tier("Right", "True"));
    let (m, _) = lower(
        &format!(
            "\
enum Deep[A] {{
  Further({deep})
  Here(A)
}}

fn here[A](t: Deep[A]) -> Int {{
  t match {{
    Here(_)    -> 10001
    Further(_) -> 10002
  }}
}}

effect Sink[A] {{
  fn put(x: A) -> ()
}}

enum Pairs[A] {{
  Next(Pairs[(A, A)], Option[use Sink[A]])
  Last(A)
}}

fn last[A](t: Pairs[A]) -> Int {{
  t match {{
    Last(_)    -> 10003
    Next(_, _) -> 10004
  }}
}}

{tiers}enum Tier12[A] {{ End(A) }}

fn left[A](t: Tier0[A]) -> Int {{
  t match {{
    Left0(_)  -> 10005
    Right0(_) -> 10006
  }}
}}

fn none(t: Tier0[Never]) -> Int {{ left(t) + 10007 }}
"
        ),
        &format!(
            "\
    host <- Host
    n = host.wait()
    add = |x: Int| x + n
    dbg(here(Here(add)))
    dbg(last(Next(Last((add, add)), None)))
    dbg(left(if n > 1 {{ {left} }} else {{ {right} }}))
    dbg(List.map([], none))"
        ),
    );
    assert!(has(&m, "10001"));
    assert!(!has(&m, "10002"));
    assert!(has(&m, "10003"));
    assert!(has(&m, "10004"));
    assert!(has(&m, "10005"));
    assert!(has(&m, "10006"));
    assert!(!has(&m, "10007"));
}

/// A function value that does not suspend may stand where one that may suspend is expected, so a
/// constructor applied to the one counts for the other.
#[test]
fn a_constructor_counts_for_a_function_type_with_other_effects() {
    let (m, _) = lower(
        "\
enum Job {
  Now(Int)
  Later(Option[fn(Int) -> Int uses { Host }])
}

fn run(job: Job) -> Int uses { Host } {
  job match {
    Now(x)         -> x
    Later(Some(f)) -> f(10001)
    Later(None)    -> 10002
  }
}

fn add(x: Int) -> Int { x + 10003 }
",
        "\
    host <- Host
    n = host.wait()
    dbg(run(if n > 1 { Now(n) } else { Later(Some(add)) }))",
    );
    assert!(has(&m, "10001"));
    assert!(has(&m, "10003"));
}

/// The body of an operation that nothing calls goes from the handlers that a branch picks.
#[test]
fn an_operation_that_nothing_calls_goes() {
    let (m, _) = lower(
        "\
effect Count {
  fn once(n: Int) -> Int
  fn never(n: Int) -> Int
}

handler Up: Count {
  fn once(n) { n + 10001 }
  fn never(n) { n + 10002 }
}

handler Down: Count {
  fn once(n) { n - 10003 }
  fn never(n) { n - 10004 }
}

fn picked(first: Bool, a: use Count, b: use Count) -> Int {
  c = if first { a } else { b }
  c.once(1)
}
",
        "\
    host <- Host
    n = host.wait()
    with Up {
      with a = Count {
        with Down {
          with b = Count { dbg(picked(n > 1, a, b)) }
        }
      }
    }",
    );
    assert!(has(&m, "10001"));
    assert!(has(&m, "10003"));
    assert!(!has(&m, "10002"));
    assert!(!has(&m, "10004"));
}

/// A guard runs before the body of its arm, so an arm whose guard gives no value stays.
#[test]
fn an_arm_stays_for_its_guard() {
    let (m, _) = lower(
        "\
fn check(n: Int) -> Int {
  n match {
    1 where panic(\"stopped by the guard\") -> 10001
    _                                      -> n * 10002
  }
}
",
        "    host <- Host
    dbg(check(host.wait()))",
    );
    assert!(has(&m, "stopped by the guard"));
    assert!(has(&m, "10002"));
}
