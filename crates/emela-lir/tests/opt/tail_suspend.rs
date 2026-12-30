//! Suspension points in tail position (`emela_lir::opt::tail_suspend`): the frame of a function that
//! only returns what it waited for is left out.
//!
//! Each test lowers a program without the Core IR optimisations, so that the small functions stay
//! functions, and looks at the edges of one of them. What programs that wait print is checked on every
//! target by the C corpus.

use crate::support;

use emela_core::{Roots, monomorphize_from};
use emela_lir::opt::{LirRules, Options};
use emela_lir::{Module, Stmt, from_core, may_suspend, to_heap_with_options, verify};
use support::try_lower_with_opt;

const PROGRAM: &str = r#"
effect Wait {
  suspend fn wait(ms: Int) -> Int
}

pub fn last(ms: Int) -> Int uses { Wait } {
  w <- Wait
  w.wait(ms)
}

pub fn through(ms: Int) -> Int uses { Wait } {
  last(ms)
}

pub fn chosen(long: Bool, ms: Int) -> Int uses { Wait } {
  if long { last(ms + 1) } else { through(ms) }
}

pub fn more(ms: Int) -> Int uses { Wait } {
  last(ms) + 1
}

pub fn dropped(ms: Int) -> () uses { Wait } {
  _ = last(ms)
}

handler Instantly: Wait {
  fn wait(ms) { ms }
}

pub fn main() {
  with Instantly {
    _ = dbg(chosen(True, 1))
    _ = dbg(more(2))
    dropped(3)
  }
}
"#;

fn heap(tail_suspend: bool) -> (Module, u32) {
    let m = try_lower_with_opt(
        &[("main.emel", PROGRAM)],
        Roots::All,
        emela_core::core_sources(),
        emela_core::bundled_files(),
        false,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let roots: Vec<_> = m
        .functions
        .iter()
        .filter(|(_, f)| f.name == "main")
        .map(|(id, _)| id)
        .collect();
    let (mono, _) = monomorphize_from(&m, &roots);
    let mut lir = from_core(mono).unwrap_or_else(|e| panic!("{e:?}"));
    let rules = LirRules {
        tail_suspend,
        ..LirRules::default()
    };
    let stats = to_heap_with_options(&mut lir, true, Options { rules });
    verify(&lir).unwrap_or_else(|errors| panic!("{errors:?}"));
    (lir, stats.tail_suspends)
}

/// How many values of `name` may suspend, and how many of them have an edge.
fn edges(m: &Module, name: &str) -> (usize, usize) {
    let (_, f) = m
        .functions
        .iter()
        .find(|(_, f)| f.name == name)
        .unwrap_or_else(|| panic!("no function {name}"));
    let mut found = (0, 0);
    for (_, s) in f.stmts.iter() {
        if let Stmt::Let {
            value, on_suspend, ..
        } = s
            && may_suspend(value)
        {
            found.0 += 1;
            found.1 += usize::from(on_suspend.is_some());
        }
    }
    found
}

#[test]
fn a_call_that_ends_the_function_has_no_edge() {
    let (m, removed) = heap(true);
    assert!(removed >= 3, "{removed}");
    assert_eq!(edges(&m, "through"), (1, 0));
    assert_eq!(edges(&m, "chosen"), (2, 0));
}

#[test]
fn a_wait_that_is_followed_by_something_keeps_its_edge() {
    let (m, _) = heap(true);
    assert_eq!(edges(&m, "more"), (1, 1));
}

/// The frame around would get the Int, which `dropped` does not return.
#[test]
fn a_result_that_is_not_returned_keeps_its_edge() {
    let (m, _) = heap(true);
    assert_eq!(edges(&m, "dropped"), (1, 1));
}

#[test]
fn without_the_rule_every_wait_has_an_edge() {
    let (m, removed) = heap(false);
    assert_eq!(removed, 0);
    assert_eq!(edges(&m, "through"), (1, 1));
    assert_eq!(edges(&m, "chosen"), (2, 2));
}

/// A missing edge anywhere else is an error of the module.
#[test]
fn the_verifier_wants_the_other_edges() {
    let (mut m, _) = heap(true);
    let (id, _) = m.functions.iter().find(|(_, f)| f.name == "more").unwrap();
    for (_, s) in m.functions[id].stmts.iter_mut() {
        if let Stmt::Let { on_suspend, .. } = s {
            *on_suspend = None;
        }
    }
    let errors = verify(&m).expect_err("the edge is missing");
    assert!(
        errors
            .iter()
            .any(|e| e.to_string().contains("no suspension edge")),
        "{errors:?}"
    );
}
