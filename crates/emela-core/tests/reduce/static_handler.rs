//! Tests of the static resolution of handlers (`emela_core::opt::handlers`), on the monomorphic
//! module a build makes.
//!
//! The observable behaviour is checked on every target by the mutation pair
//! `static_handlers_fused.emel` / `static_handlers_expanded.emel` of `emela-driver`.

use crate::support;

use emela_core::{Callee, Expr, Function, Lit, Module, TypeId};
use support::lower_files_mono_with_stats;

/// An effect with a handler that has a state, and one that uses the effect from outside.
const NUM: &str = "\
effect Num {
  fn add(x: Int) -> Int
}

handler Plus(n: Int): Num {
  init(n: Int) { Self(n:) }
  fn add(x) { x + self.n }
}

handler Twice: Num {
  fn add(x) {
    n <- Num
    n.add(n.add(x))
  }
}

fn sum(n: Int, acc: Int) -> Int uses { Num } {
  if n == 0 { acc } else {
    num <- Num
    sum(n - 1, num.add(acc))
  }
}
";

fn lower(main: &str) -> (Module, emela_core::opt::Stats) {
    // The imports of `main` go first.
    let decls = main.lines();
    let (imports, rest): (Vec<_>, Vec<_>) = decls.partition(|l| l.starts_with("import "));
    let src = format!("{}\n{NUM}\n{}", imports.join("\n"), rest.join("\n"));
    lower_files_mono_with_stats(&[("main.emel", &src)], "c", true)
}

/// The functions whose name starts with `prefix`.
fn functions<'m>(m: &'m Module, prefix: &str) -> Vec<&'m Function> {
    m.functions
        .iter()
        .map(|(_, f)| f)
        .filter(|f| f.name.starts_with(prefix))
        .collect()
}

/// How many nodes of `e` satisfy `p`.
fn count(e: &Expr, p: &dyn Fn(&Expr) -> bool) -> usize {
    let mut n = usize::from(p(e));
    e.for_each_child(&mut |c| n += count(c, p));
    n
}

fn is_lookup(e: &Expr) -> bool {
    matches!(e, Expr::Use { .. })
}

fn is_operation(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Call {
            callee: Callee::Op { .. },
            ..
        }
    )
}

fn takes_a_table(m: &Module, f: &Function) -> bool {
    f.params.iter().any(|&p| m.locals[p].ty == TypeId::EVIDENCE)
}

/// The function gets the state of the handler instead of the table, and calls no closure.
#[test]
fn a_loop_calls_a_known_operation_without_the_table() {
    let (m, stats) = lower("fn main() { with Plus(2) { dbg(sum(3, 0)) } }");
    assert!(stats.handlers > 0, "{stats:?}");
    let [sum] = functions(&m, "sum")[..] else {
        panic!("one copy, and the original is gone");
    };
    assert_eq!(count(&sum.body, &is_lookup), 0);
    assert_eq!(count(&sum.body, &is_operation), 0);
    assert!(!takes_a_table(&m, sum));
    assert_eq!(sum.params.len(), 3);
}

/// Two states of one handler share the copy, another handler gets its own.
#[test]
fn a_copy_is_made_for_a_handler_and_not_for_its_state() {
    let (m, _) = lower(
        "\
fn main() {
  with Plus(2) { dbg(sum(3, 0)) }
  with Plus(5) {
    dbg(sum(3, 0))
    with Twice { dbg(sum(3, 0)) }
  }
  ()
}",
    );
    let names: Vec<&str> = functions(&m, "sum").iter().map(|f| &*f.name).collect();
    assert_eq!(names, ["sum[by Plus]", "sum[by Twice]"]);
}

/// A handler of an effect that the function does not use makes no difference for its copy.
#[test]
fn a_copy_does_not_depend_on_an_effect_it_does_not_use() {
    let (m, _) = lower(
        "\
effect Other {
  fn other() -> Int
}

handler First: Other { fn other() { 1 } }
handler Second: Other { fn other() { 2 } }

fn both() -> Int uses { Num, Other } {
  o <- Other
  sum(o.other(), 0)
}

fn main() {
  with Plus(2) {
    with First { dbg(both()) }
    with Second { dbg(both()) }
  }
  ()
}",
    );
    assert_eq!(functions(&m, "sum").len(), 1);
}

/// A handler that a branch picks is not known, so its operation is called through the value.
#[test]
fn an_operation_of_an_unknown_handler_stays() {
    let (m, _) = lower(
        "\
fn picked(first: Bool, a: use Num, b: use Num) -> Int {
  n = if first { a } else { b }
  n.add(1)
}

fn main() {
  with (
    a = Plus(1),
    b = Twice,
    Plus(3),
  ) {
    dbg(picked(sum(1, 1) == 4, a, b))
  }
  ()
}",
    );
    let all: usize = m
        .functions
        .iter()
        .map(|(_, f)| count(&f.body, &is_operation))
        .sum();
    assert!(all > 0);
}

/// A function that calls itself inside a `with` gets a longer chain of handlers on every call.
/// The copies are finitely many, and the last one looks the handler up.
#[test]
fn a_function_that_opens_a_handler_around_itself_has_few_copies() {
    let (m, _) = lower(
        "\
fn nested(depth: Int) -> Int uses { Num } {
  if depth == 0 { sum(1, 1) } else {
    with Twice { nested(depth - 1) }
  }
}

fn main() { with Plus(1) { dbg(nested(9)) } }",
    );
    let copies = functions(&m, "nested");
    assert!((2..=5).contains(&copies.len()), "{}", copies.len());
}

/// Handlers that all depend on the ones around them have a path for each order between them. A copy
/// does not take a parameter for each path.
#[test]
fn a_copy_takes_few_parameters_for_handlers_that_depend_on_many() {
    let aliases = |names: &[&str]| -> String {
        let alias = |n: &&str| format!("  {} <- {n}\n", n.to_lowercase());
        names.iter().map(alias).collect()
    };
    let mut src = String::new();
    let mut open = String::new();
    let names = ["Aa", "Bb", "Cc", "Dd", "Ee", "Ff", "Gg"];
    for (i, name) in names.iter().enumerate() {
        let sum: String = names[..i]
            .iter()
            .map(|n| format!(" + {}.get()", n.to_lowercase()))
            .collect();
        let opened = aliases(&names[..i]);
        src += &format!(
            "effect {name} {{ fn get() -> Int }}\n\
             handler {name}Of(n: Int): {name} {{\n  init(n: Int) {{ Self(n:) }}\n  \
             fn get() {{\n{opened}  self.n{sum}\n  }}\n}}\n"
        );
        open += &format!("{name}Of({i}),\n");
    }
    let all: Vec<String> = names
        .iter()
        .map(|n| format!("{}.get()", n.to_lowercase()))
        .collect();
    let opened = aliases(&names);
    let uses = names.join(", ");
    src += &format!(
        "fn all(n: Int) -> Int uses {{ {uses} }} {{\n{opened}  \
         if n == 0 {{ 0 }} else {{ {} + all(n - 1) }}\n}}\n\
         fn main() {{\n  with (\n{open}) {{ dbg(all(3)) }}\n  ()\n}}\n",
        all.join(" + ")
    );
    let (m, _) = lower(&src);
    let most = m.functions.iter().map(|(_, f)| f.params.len()).max();
    assert!(most <= Some(20), "{most:?}");
}

/// The failure of an operation is the failure of the function that implements it, whatever the
/// effect declares.
#[test]
fn a_direct_call_fails_when_the_implementation_does() {
    let (m, _) = lower(
        "\
error Bad

effect Check {
  fn check(x: Int) -> Int fails Bad
}

handler Accepts: Check { fn check(x) { x } }
handler Rejects: Check { fn check(x) { fail Bad } }

fn run(n: Int) -> Int uses { Check } {
  c <- Check
  if n == 0 { 0 } else { c.check(n) escape { Bad -> run(n - 1) + 1 } }
}

fn main() {
  with Accepts { dbg(run(2)) }
  with Rejects { dbg(run(2)) }
  ()
}",
    );
    let fails = |name: &str| {
        functions(&m, name)
            .iter()
            .map(|f| f.fails)
            .collect::<Vec<_>>()
    };
    assert_eq!(fails("Accepts.check"), [false]);
    assert_eq!(fails("Rejects.check"), [true]);
}

/// An effect that waits, with a handler that has a release.
const WAITS: &str = "\
import Std.Clock.{Clock, SystemClock}
effect Slow {
  suspend fn wait() -> Int
}

handler Sleeps(n: Int): Slow {
  init(n: Int) { Self(n:) }
  release {
    dbg(self.n)
    ()
  }
  fn wait() {
    clock <- Clock
    clock.sleep(1)
    self.n
  }
}
";

/// Nothing calls the operation that waits, so nothing of the program can wait: it has no scheduler
/// and no function marked as suspending. The release of the handler runs all the same.
#[test]
fn an_unused_handler_that_waits_leaves_only_its_release() {
    let (m, _) = lower(&format!(
        "{WAITS}
fn main() -> () uses {{ Async }} {{
  with (SystemClock, Sleeps(1), Plus(2)) {{ dbg(sum(3, 0)) }}
  ()
}}"
    ));
    assert!(m.scheduler.is_none());
    assert!(m.functions.iter().all(|(_, f)| !f.suspends));
    assert_eq!(functions(&m, "Rootstock.Scheduler").len(), 0);
    assert_eq!(functions(&m, "Sleeps$release").len(), 1);
    // The function that makes the handler value.
    assert!(functions(&m, "Sleeps").iter().all(|f| f.name != "Sleeps"));
}

/// The same program with a call of the operation keeps the scheduler.
#[test]
fn a_program_that_waits_keeps_the_scheduler() {
    let (m, _) = lower(&format!(
        "{WAITS}
fn main() -> () uses {{ Async }} {{
  slow <- Slow
  with (SystemClock, Sleeps(1), Plus(2)) {{ dbg(slow.wait() + sum(3, 0)) }}
  ()
}}"
    ));
    assert!(m.scheduler.is_some());
    assert!(functions(&m, "main").iter().all(|f| f.suspends));
}

/// `Exit.attempt` asks the scheduler whether an interruption unwinds the code. In a program that
/// cannot suspend, none does, and `Exit.attempt` is all that is left of the scheduler.
#[test]
fn an_attempt_alone_needs_no_scheduler() {
    let attempt = "dbg(Exit.attempt(|| 10 / sum(3, 0)))";
    let (m, _) = lower(&format!(
        "import Std.Exit.{{Exit}}
fn main() {{ with Plus(2) {{ {attempt} }} }}"
    ));
    assert!(m.scheduler.is_none());
    let mut left: Vec<&str> = (functions(&m, "Rootstock.Scheduler").iter())
        .map(|f| f.name.split('[').next().unwrap_or(&f.name))
        .collect();
    left.sort_unstable();
    left.dedup();
    assert_eq!(
        left,
        ["attempt", "attempt_kept", "goes_on", "is_unwound"]
            .map(|f| format!("Rootstock.Scheduler.{f}"))
    );
    let body = |name: &str| {
        let [f] = functions(&m, &format!("Rootstock.Scheduler.{name}"))[..] else {
            panic!("one function {name}");
        };
        &f.body
    };
    assert!(matches!(body("is_unwound"), Expr::Lit(Lit::Bool(false))));
    assert!(matches!(body("goes_on"), Expr::Lit(Lit::Unit)));

    // With something that waits, the attempt is interrupted by the scheduler.
    let (m, _) = lower(&format!(
        "import Std.Exit.{{Exit}}
{WAITS}
fn main() -> () uses {{ Async }} {{
  with (SystemClock, Sleeps(1), Plus(2)) {{
    slow <- Slow
    dbg(slow.wait())
    {attempt}
  }}
  ()
}}"
    ));
    assert!(m.scheduler.is_some());
    assert!(
        functions(&m, "Rootstock.Scheduler.is_unwound")
            .iter()
            .all(|f| { !matches!(f.body, Expr::Lit(_)) })
    );
}

/// `Cause.raise` raises a copy of the cause, about which the scheduler notes what it noted about the
/// cause. In a program that cannot suspend nothing reads that, and the copy needs no scheduler.
#[test]
fn raising_a_cause_alone_needs_no_scheduler() {
    let raise = "Exit.attempt(|| 10 / sum(3, 0)) match {
      Success(n) -> n
      Failure(cause) -> Cause.raise(cause)
    }";
    let imports = "import Std.Cause.{Cause}\nimport Std.Exit.{Exit, Failure, Success}";
    let (m, _) = lower(&format!(
        "{imports}
fn main() {{ with Plus(2) {{ dbg({raise}) }} }}"
    ));
    assert!(m.scheduler.is_none());
    assert_eq!(functions(&m, "Rootstock.Scheduler.renew").len(), 1);
    assert!(functions(&m, "Rootstock.Scheduler.copy_marks").is_empty());
    let [keep_marks] = functions(&m, "Rootstock.Scheduler.keep_marks")[..] else {
        panic!("one function keep_marks");
    };
    assert!(matches!(keep_marks.body, Expr::Lit(Lit::Unit)));

    // With something that waits, the copy gets the marks.
    let (m, _) = lower(&format!(
        "{imports}
{WAITS}
fn main() -> () uses {{ Async }} {{
  with (SystemClock, Sleeps(1), Plus(2)) {{
    slow <- Slow
    dbg(slow.wait())
    dbg({raise})
  }}
  ()
}}"
    ));
    assert!(m.scheduler.is_some());
    assert!(
        functions(&m, "Rootstock.Scheduler.keep_marks")
            .iter()
            .all(|f| !matches!(f.body, Expr::Lit(_)))
    );
}

/// A function value gets the whole table. The handlers in it that nothing looks up go, the one
/// that the function looks up stays.
#[test]
fn a_table_holds_only_the_handlers_that_are_looked_up() {
    let (m, _) = lower(
        "\
effect Other {
  fn other() -> Int
}

handler Unused: Other { fn other() { 1 } }

fn main() {
  with (Unused, Plus(2)) {
    num <- Num
    dbg(List.map([1, 2], |x| num.add(x)))
  }
  ()
}",
    );
    assert_eq!(functions(&m, "Unused").len(), 0);
    let provided = |name: &str| -> usize {
        let of = |e: &Expr| {
            matches!(e, Expr::Provide { bindings, .. }
                if bindings.iter().any(|(e, _)| m.effects[*e].name.ends_with(name)))
        };
        m.functions.iter().map(|(_, f)| count(&f.body, &of)).sum()
    };
    assert_eq!(provided("Other"), 0);
}

/// Without the optimisation the table stays.
#[test]
fn nothing_is_resolved_without_optimisation() {
    let src = format!("{NUM}\nfn main() {{ with Plus(2) {{ dbg(sum(3, 0)) }} }}");
    let (m, stats) = lower_files_mono_with_stats(&[("main.emel", &src)], "c", false);
    assert_eq!(stats.handlers, 0);
    assert!(takes_a_table(&m, functions(&m, "sum")[0]));
}
