//! Diagnostics of `scoped with` (`[fn.block]`): a `scoped with` without a rest, and the rules
//! of `with` that hold for its rest (`[effect.with]`, `[effect.escape]`, `[effect.dyn-handler]`).

use emela_driver::{Typecheck, render};

use super::check_files;
use super::dyn_handler::diagnostics;

/// What the programs below use.
const DECLARATIONS: &str = r#"import Std.State.{State}
effect Logger { fn info(msg: String) -> () }
effect Reader { fn read() -> Int }
handler Quiet: Logger { fn info(_) { () } }
"#;

/// `src` after [`DECLARATIONS`] has the diagnostics `expected`, one per line.
#[track_caller]
fn check(src: &str, expected: &[&str]) {
    let found = diagnostics("", DECLARATIONS, src);
    assert_eq!(found, expected, "\n{}", found.join("\n"));
}

/// `[diag.list]`: one that is the last statement of its block is E1117, with a help and no note.
#[test]
fn without_a_rest() {
    let src = "effect Logger { fn info() -> () }\nhandler Quiet: Logger { fn info() { () } }\nfn main() {\n  scoped with Quiet\n}\n";
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[("app/Pome.toml", ""), ("app/src/main.emel", src)],
        "app",
        &mut frontend,
    );
    let text = render(&analysis.diagnostics, &analysis.sources, false);
    assert!(text.contains(":4:3 ]"), "{text}");
    assert!(
        text.contains("error[E1117]: this `scoped with` has nothing after it\n"),
        "{text}"
    );
    assert!(!text.contains("= note"), "{text}");
    let help = "= help: write after it the statements that use what it opens";
    assert!(text.contains(help), "{text}");
}

/// The rules of `with` hold for the rest: a capability does not leave the block, the arguments of
/// the items do not see the names of the same statement, the names end with the block, the rest
/// has the type of the block, and an item without a name provides its effect to the rest only.
#[test]
fn the_rules_of_with() {
    check(
        r#"fn leaves() -> use State[Int] {
  scoped with s = State(0)
  s
}
fn same_items() -> Int {
  scoped with a = State(b.get()), b = State(1)
  a.get()
}
fn mismatch() -> Int {
  scoped with Quiet
  "one"
}
fn after_the_block() -> Int {
  x = {
    scoped with s = State(0)
    s.get()
  }
  x + s.get()
}
fn provided() -> () uses {} {
  scoped with Quiet
  log <- Logger
  log.info("a")
}
fn not_provided() -> () uses {} {
  log <- Logger
  log.info("a")
  scoped with Quiet
  ()
}
fn main() { () }
"#,
        &[
            "6:25 error[E2101]: cannot find value `b` in this scope",
            "= help: the items of a `with` are evaluated outside it: bind `b` in an outer `with`",
            "18:7 error[E2101]: cannot find value `s` in this scope",
            "= help: did you mean `x`?",
            "3:3 error[E4405]: capability `s` leaves the `with` that made it",
            "11:3 error[E3001]: type mismatch: expected `Int`, found `String`",
            "27:3 error[E4301]: effect `Logger` is not declared in `uses`",
            "= help: add it to `uses` or provide it with `with`",
        ],
    );
}

/// `[effect.dyn-handler]`: the last expression of the rest is a provide position when the block is
/// one, and the setup before it is not.
#[test]
fn provide_positions_of_the_rest() {
    check(
        r#"dyn handler Counter(from: Int) -> Reader {
  scoped with n = State(from), log = Quiet
  log.info("setup")
  scoped with step = State(1)
  if from > 0 {
    scoped with m = State(2)
    provide { fn read() { n.get() + m.get() } }
  } else {
    provide { fn read() { n.get() * step.get() } }
  }
}
dyn handler Without() -> Reader {
  scoped with n = State(1)
  n.get()
}
dyn handler Early() -> Reader {
  scoped with n = State(1)
  provide { fn read() { n.get() } }
  provide { fn read() { 1 } }
}
fn main() { () }
"#,
        &[
            "18:3 error[E4018]: `provide` cannot be written here: it must be in a provide position of a `dyn handler`",
            "14:3 error[E4019]: this path of `dyn handler` ends without `provide`",
        ],
    );
}
