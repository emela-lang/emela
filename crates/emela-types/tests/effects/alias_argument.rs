//! An effect alias written as an argument of a call (`[effect.use]`): `f(x)` with `x <- E` is
//! `with h = E { f(h) }`.

use super::render_effects;

const DECLS: &str = r#"
import Std.Queue.{Queue}
import Std.State.{State}
import Std.Task.{Tasks}

effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
  fn tell(log: use Logger) -> ()
}

effect Audit of Logger

effect Keep {
  fn keep(f: fn() -> ()) -> ()
}

effect Files {
  handler Open(path: String): Logger
}

handler Quiet: Logger {
  fn info(msg) { () }
}

handler Kept(log: use Logger): Logger {
  init(log: use Logger) { Self(log:) }
  fn info(msg) { () }
}

type Box(log: use Logger)

type Sink(n: Int)

fn write(sink: Sink, log: use Logger) { log.info("a") }

error Bad(log: use Logger)

error Stop

fn audit(log: use Logger) { log.info("a") }

fn note(msg: String, log: use Logger) { log.info(msg) }

fn copy(from: use Logger, to: use Logger) { to.info("a") }

fn size(log: use Logger) -> Int { 1 }

fn same[C: Capability](a: C, b: C) { () }

fn id[A](a: A) -> A { a }

fn ignore[A](a: A) { () }

fn second[A](log: use Logger, a: A) -> A { a }

fn hold(log: use Logger) { || log.info("late") }

fn boxed(log: use Logger) -> Box { Box(log:) }

fn stop() -> String fails Stop { fail Stop }

fn give(log: use Logger, f: fn(use Logger) -> ()) { f(log) }

fn put(s: use State[List[use Logger]]) { () }

fn by_name() -> String uses { Logger } {
  log <- Logger
  log.info("a")
  "a"
}
"#;

fn is_diagnostic(l: &&str) -> bool {
    l.starts_with('`') || l.starts_with("resolve:")
}

/// The diagnostics of `src`, each of which has to contain the text of the same place in `expected`.
#[track_caller]
fn reports(src: &str, expected: &[&str]) {
    let out = render_effects(&format!("{DECLS}{src}"));
    let found: Vec<&str> = out.lines().filter(is_diagnostic).collect();
    assert_eq!(found.len(), expected.len(), "{src}\n{found:#?}");
    for (f, e) in found.iter().zip(expected) {
        assert!(f.contains(e), "{src}\n{found:#?}");
    }
}

/// The type of a fn with the statements `body`, which has no mistake.
#[track_caller]
fn ty(body: &str) -> String {
    let out = render_effects(&format!("{DECLS}fn f() {{\n  {body}\n}}\n"));
    let found: Vec<&str> = out.lines().filter(is_diagnostic).collect();
    assert!(found.is_empty(), "{body}\n{found:#?}");
    out.lines()
        .find_map(|l| l.strip_prefix("f: "))
        .unwrap_or_else(|| panic!("{out}"))
        .to_owned()
}

/// Each place of an argument, and what is called. The call adds E to R, not h.
#[test]
fn every_argument_of_a_call() {
    for call in [
        "audit(log)",
        "note(\"a\", log)",
        "note(log: log, msg: \"a\")",
        "note(\"a\", log:)",
        "log |> audit",
        "log |> audit()",
        "log |> copy(log)",
        "log |> copy(to: log)",
        "\"a\" |> note(log)",
        "\"a\" |> note(log:)",
        "\"a\" |> (note(log))",
        "Sink(n: 1).write(log)",
        "(|l| audit(l))(log)",
        "id(audit)(log)",
        "copy(log, log)",
        "same(log, log)",
    ] {
        assert_eq!(
            ty(&format!("log <- Logger\n  {call}")),
            "fn() -> () uses { Logger }",
            "{call}"
        );
    }
    // An operation of a capability, through an effect alias and through a capability value.
    assert_eq!(
        ty("log <- Logger\n  clock <- Clock\n  clock.tell(log)"),
        "fn() -> () uses { Logger, Clock }"
    );
    assert_eq!(
        ty("log <- Logger\n  with clock = Clock { clock.tell(log) }"),
        "fn() -> () uses { Logger, Clock }"
    );
    // A parameter that is a function.
    reports(
        "fn f(g: fn(use Logger) -> ()) uses { Logger } {\n  log <- Logger\n  g(log)\n}\n",
        &[],
    );
}

/// E is what the alias names, an effect with its type arguments or a label.
#[test]
fn what_the_alias_names() {
    assert_eq!(ty("a <- Audit\n  audit(a)"), "fn() -> () uses { Audit }");
    assert_eq!(
        ty("a <- Audit\n  log <- Logger\n  copy(a, log)"),
        "fn() -> () uses { Logger, Audit }"
    );
    assert_eq!(
        ty(
            "n <- State[Int]\n  s <- State[String]\n  second2(n, s)\n}\nfn second2(n: use State[Int], s: use State[String]) {\n  ()"
        ),
        "fn() -> () uses { State[Int], State[String] }"
    );
    // The type arguments of Tasks are inferred.
    assert_eq!(
        ty(
            "tasks <- Tasks\n  start(tasks)\n}\nfn start(tasks: use Tasks[{}, {}]) -> Int {\n  tasks.start(|| 1).join()"
        ),
        "fn() -> Int uses { Tasks[{}, {}] }"
    );
    // The label is provided by its item, and the effect is not.
    reports(
        "fn main() {\n  a <- Audit\n  with Audit by Quiet { audit(a) }\n}\n",
        &[],
    );
    reports(
        "fn main() {\n  log <- Logger\n  with Audit by Quiet {\n    a <- Audit\n    audit(a)\n    audit(log)\n  }\n}\n",
        &["unhandled effects Logger"],
    );
    // E is resolved at the call, not where the alias is declared.
    reports(
        "fn main() {\n  log <- Logger\n  with Quiet { audit(log) }\n}\n",
        &[],
    );
    // A named item provides nothing by name.
    reports(
        "fn main() {\n  log <- Logger\n  with quiet = Quiet { audit(log) }\n}\n",
        &["unhandled effects Logger"],
    );
}

/// Two aliases of one effect with the same type arguments share one h, so they are one capability
/// for a type parameter. The type arguments are compared as types, not as text.
#[test]
fn aliases_of_one_effect_share_a_capability() {
    for [a, b] in [
        ["Logger", "Logger"],
        ["Audit", "Audit"],
        ["Queue[Int]", "Queue[ Int ]"],
        ["Queue[fn() -> Int]", "Queue[fn() -> Int fails {} uses {}]"],
        ["Queue[(Int, List[String])]", "Queue[(Int, List[String])]"],
        [
            "Queue[fn(Int) -> () uses { Logger, Clock }]",
            "Queue[fn(Int) -> () uses { Clock, Logger }]",
        ],
    ] {
        reports(
            &format!("fn f() {{\n  a <- {a}\n  b <- {b}\n  same(a, b)\n}}\n"),
            &[],
        );
    }
}

/// The with is around the call, with its callee and its other arguments. h provides nothing by
/// name and has no release, so what is evaluated there keeps its meaning, its E and its R.
#[test]
fn the_rest_of_the_call_keeps_its_type() {
    assert_eq!(
        ty("log <- Logger\n  note(by_name(), log)"),
        "fn() -> () uses { Logger }"
    );
    assert_eq!(
        ty("log <- Logger\n  note(stop(), log)"),
        "fn() -> () fails Stop uses { Logger }"
    );
    assert_eq!(
        ty("log <- Logger\n  note(fail Stop, log)"),
        "fn() -> () fails Stop uses { Logger }"
    );
    assert_eq!(
        ty("log <- Logger\n  second(log, size(log))"),
        "fn() -> Int uses { Logger }"
    );
    assert_eq!(
        ty("log <- Logger\n  clock <- Clock\n  second(log, clock.now())"),
        "fn() -> Int uses { Logger, Clock }"
    );
    // An alias declared in an argument.
    assert_eq!(
        ty("log <- Logger\n  second(log, {\n    log <- Audit\n    size(log)\n  })"),
        "fn() -> Int uses { Logger, Audit }"
    );
    // A capability of the caller goes through the call.
    reports(
        "fn f(c: use Logger) uses { Logger } {\n  log <- Logger\n  audit(second(log, c))\n}\n",
        &[],
    );
    // A `break` in another argument.
    reports(
        "fn f() uses { Logger } {\n  log <- Logger\n  for n <- |out| List.each([1, 2], |n| out.yield(\"#{n}\")) {\n    note(if n == \"2\" { break } else { n }, log)\n  }\n}\n",
        &[],
    );
    // An x in a function inside an argument belongs to the call there: the caller of the function
    // provides Logger.
    assert_eq!(
        ty("log <- Logger\n  || audit(log)"),
        "fn() -> fn() -> () uses { Logger }"
    );
}

/// `[effect.escape]`: the capability ends with the call (E4405), wherever the value or the error of
/// the call would take it.
#[test]
fn the_capability_ends_with_the_call() {
    for body in [
        "id(log)",
        "log |> id",
        "hold(log)",
        "hold(log)()",
        "g = hold(log)\n  g()",
        "Some(log)",
        "log |> Some",
        "Box(log:)",
        "Box(log: log).log.info(\"a\")",
        "boxed(log).log.info(\"a\")",
        "id([hold(log)])",
        "audit(id(log))",
        "fail Bad(log:)",
        "x: use Logger = id(log)\n  ()",
        "with Quiet { id(log) }",
        // A group outlives the call.
        "with tasks = Tasks() { tasks.start(hold(log)).join() }",
        // A type fixed outside the call.
        "s <- State[List[use Logger]]\n  s.set([log2(log)])\n}\nfn log2(log: use Logger) -> use Logger {\n  log",
    ] {
        reports(
            &format!("fn f() {{\n  log <- Logger\n  {body}\n}}\n"),
            &["from: AliasedCall"],
        );
    }
    // The fields of a handler outlive the calls of its init (`[effect.handler]`).
    for value in [
        "Self(log:)",
        "Self(log: id(log))",
        "Self(log: boxed(log).log)",
    ] {
        reports(
            &format!(
                "handler Holds(log: use Logger): Logger {{\n  init {{\n    log <- Logger\n    {value}\n  }}\n  fn info(msg) {{ () }}\n}}\n"
            ),
            &["from: AliasedCall"],
        );
    }
    // Named by the first alias written when several share it.
    reports(
        "fn f() {\n  a <- Logger\n  b <- Logger\n  second(b, a)\n}\n",
        &["cap: \"b\", from: AliasedCall"],
    );
    // Written as a `with`, the message is that of a `with`.
    reports(
        "fn f() {\n  with log = Logger { id(log) }\n}\n",
        &["from: With"],
    );
}

/// A function given to the callee takes the capability of the call only as long as the call.
#[test]
fn functions_inside_the_call() {
    reports(
        "fn f() uses { Logger } {\n  log <- Logger\n  give(log, |l| l.info(\"a\"))\n}\n",
        &[],
    );
    reports(
        "fn f() uses { Logger, Keep } {\n  log <- Logger\n  k <- Keep\n  give(log, |l| k.keep(|| l.info(\"a\")))\n}\n",
        &["effect set mismatch: expected `uses {}`, found `uses { l }`"],
    );
    // Reported at the body of f, which has several lines, so not with `reports`.
    let out = render_effects(&format!(
        "{DECLS}fn f() uses {{ Logger }} {{\n  log <- Logger\n  with tasks = Tasks() {{ give(log, |l| ignore(tasks.start(|| l.info(\"a\")))) }}\n}}\n"
    ));
    assert!(
        out.contains("CapabilityLeak { cap: \"l\", from: Call("),
        "{out}"
    );
}

/// The places that stay E4404.
#[test]
fn the_alias_is_still_no_value() {
    for body in [
        "log",
        "x = log",
        "[log]",
        "(log, 1)",
        "audit((log))",
        "(log) |> audit",
        "audit({ log })",
        "id([log])",
        "if True { log } else { panic(\"a\") }",
        "loop go(l: log) { () }",
        "loop go(log:) { () }",
        "with Kept(log) { () }",
        "with k = Kept(log:) { () }",
        "with Audit by Kept(log) { audit2() }\n}\nfn audit2() uses { Audit } {\n  a <- Audit\n  audit(a)",
        "with Audit by log { () }",
        "\"#{log}\"",
    ] {
        let out = render_effects(&format!(
            "{DECLS}fn f() {{\n  log <- Logger\n  {body}\n}}\n"
        ));
        let found: Vec<&str> = out.lines().filter(|l| l.starts_with("resolve:")).collect();
        assert_eq!(found.len(), 1, "{body}\n{found:#?}");
        assert!(
            found[0].contains("`log` is an effect alias, not a value"),
            "{body}\n{found:#?}"
        );
    }
    // A record update is not a call.
    let out = render_effects(&format!(
        "{DECLS}fn f(b: Box) {{\n  log <- Logger\n  Box(log:, ..b)\n}}\n"
    ));
    assert!(out.contains("resolve: `log` is an effect alias"), "{out}");
}

/// What is wrong with the alias is reported once, where it is declared, and not at the argument.
#[test]
fn an_alias_that_is_wrong() {
    reports(
        "fn f() {\n  io <- Io\n  id(io)\n  ()\n}\n",
        &["UseHostEffect"],
    );
    reports(
        "fn f() {\n  x <- Nope\n  audit(x)\n}\n",
        &["undefined effect `Nope`"],
    );
}

/// The examples of the specification (`[effect.use]`, `[effect.escape]`).
#[test]
fn examples_of_the_specification() {
    // `drain(q)` after `q <- Queue[Int]`.
    reports(
        "fn drain(q: use Queue[Int]) { q.offer(1) }\n\nfn rest() {\n  q <- Queue[Int]\n  drain(q)\n}\n",
        &[],
    );
    reports(
        "fn make() uses { Logger } {\n  log <- Logger\n  hold(log)\n}\n",
        &["cap: \"log\", from: AliasedCall"],
    );
}

/// The R of a fn without `uses` is one type in its own body, so a self call there cannot take
/// another capability for a parameter whose operations are called: the capability of the call would
/// be the one in the R of the fn. With `uses`, each call has its own.
#[test]
fn self_calls() {
    let walk = |uses: &str| {
        format!(
            "fn walk(n: Int, l: use Logger) -> (){uses} {{\n  log <- Logger\n  l.info(\"a\")\n  if n == 0 {{ () }} else {{ walk(n - 1, log) }}\n}}\n"
        )
    };
    reports(&walk(" uses { Logger }"), &[]);
    reports(&walk(""), &["cap: \"log\", from: AliasedCall"]);
}
