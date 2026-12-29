//! A check that takes what is in the bodies of the bundled core from an earlier check
//! (`check_program_knowing`) finds what a check that infers it does.

use crate::common;

use emela_resolve::ModuleId;
use emela_resolve::hir::{DefModule, Program};
use emela_types::{CheckOptions, KnownTypes, ProgramTypes, check_program, check_program_knowing};

use common::{resolve_main, resolve_main_with};

/// Uses fns, handlers and layers of the core whose types, requirements and waiting parts are
/// inferred, in definitions of every kind, with errors among them.
const PROGRAM: &str = r##"
import Std.Clock.{Clock}
import Std.Console.{Console}
import Std.Map
import Std.Platform.{Platform}
import Std.Queue.{Queue}
import Std.Task.{Tasks}

error Empty

type Box[A](value: A, names: List[String])

effect Store {
  fn load() -> Int
}

handler Memory(start: Int): Store {
  init(start: Int) { Self(start:) }
  fn load() { self.start }
}

handler Waits(first: Int): Store {
  init() {
    with q = Queue[Int](capacity: 1) {
      q.offer(1)
      Self(first: q.take())
    }
  }
  fn load() { self.first }
}

const LIMIT = List.length([1, 2, 3])

fn reverse[A](b: Box[A]) {
  (b.value, b.names.map(String.length).reverse())
}

fn counts(words: List[String]) {
  words.fold(Map.empty(), |m, w| Map.insert(m, w, LIMIT))
}

fn shown() {
  log <- Console
  log.print_line("#{counts(["a"])}")
}

fn first(xs: List[Int]) -> Int {
  xs.get(0).or_fail(Empty)
}

fn both() {
  with tasks = Tasks() {
    a = tasks.start(|| shown())
    b = tasks.start(|| (use Clock).now())
    (a.join(), b.join())
  }
}

fn main() {
  with Platform() {
    both()
    with Memory(start: 1) { dbg((use Store).load()) }
    with Waits() { dbg((use Store).load()) }
    dbg(Box(value: 1, names: ["x"]).reverse())
    x: String = first([])
  }
}
"##;

/// What is in the core, from the check of a program with nothing of its own.
fn core() -> KnownTypes {
    let (program, _, _) = resolve_main("");
    KnownTypes::new(&program, &check_program(&program)).expect("the core has no diagnostics")
}

fn in_core(program: &Program, module: ModuleId) -> bool {
    program.modules[module].is_core
}

/// Everything the tables have about definitions, and about the expressions outside the core.
fn tables(program: &Program, types: &ProgramTypes) -> Vec<String> {
    let mut out = Vec::new();
    for (def, data) in program.defs.iter() {
        let sig = types.sigs.get(def);
        let uses = types.handler_uses.get(def);
        let fails = types.handler_fails.get(def);
        let layer = types.layers.get(def);
        let waits = [false, true].map(|part| types.waiting_parts.contains(&(def, part)));
        out.push(format!(
            "{def:?} {}: {sig:?} {uses:?} {fails:?} {layer:?} {waits:?}",
            data.name
        ));
    }
    for (expr, data) in program.exprs.iter() {
        if !in_core(program, data.span.module) {
            let ty = types.exprs.get(expr);
            let args = types.type_args.get(expr);
            let errors = types.errors.get(expr);
            let effects = types.effects.get(expr);
            let with = types.with_handlers.get(expr);
            out.push(format!(
                "{expr:?}: {ty:?} {args:?} {errors:?} {effects:?} {with:?}"
            ));
        }
    }
    out.extend(types.diags.iter().map(|d| format!("{d:?}")));
    out
}

#[test]
fn known_types_are_what_inference_finds() {
    let core = core();
    let (program, main, _) = resolve_main(PROGRAM);
    let options = CheckOptions {
        entry: Some(main),
        main: program.modules[main]
            .items
            .iter()
            .copied()
            .find(|&def| program.defs[def].name == "main"),
        tests: Vec::new(),
    };
    let inferred = emela_types::check_program_with(&program, &options);
    let known = check_program_knowing(&program, &options, &core);
    assert!(inferred.has_core && !known.has_core);
    assert!(!inferred.diags.is_empty());
    let (inferred, known) = (tables(&program, &inferred), tables(&program, &known));
    for (inferred, known) in inferred.iter().zip(&known) {
        assert_eq!(inferred, known);
    }
    assert_eq!(inferred.len(), known.len());
}

/// The tables have nothing for the expressions in the core.
#[test]
fn the_bodies_of_the_core_are_not_inferred() {
    let (program, _, _) = resolve_main("fn f() { [1].map(|x| x) }");
    let types = check_program_knowing(&program, &CheckOptions::default(), &core());
    let typed = |core: bool| {
        types
            .exprs
            .iter()
            .filter(|&(expr, _)| in_core(&program, program.exprs[expr].span.module) == core)
            .count()
    };
    assert_eq!(typed(true), 0);
    assert!(typed(false) > 0);
}

/// Types known from other modules of the core are not used: their definitions would be taken for
/// those of this program.
#[test]
fn a_program_that_reads_another_core_is_inferred() {
    let core = core();
    let (program, _, _) = resolve_main_with("fn f() { 1 }", &[("Extra", "pub fn g() { 2 }")]);
    let types = check_program_knowing(&program, &CheckOptions::default(), &core);
    assert!(types.has_core);
    let g = program
        .defs
        .iter()
        .find(|(_, d)| {
            d.name == "g" && matches!(d.module, DefModule::Source(m) if in_core(&program, m))
        })
        .unwrap();
    assert!(types.sigs.get(g.0).is_some());
}

/// Nothing is kept of a core with an error in it, which the next check has to report again.
#[test]
fn a_core_with_diagnostics_is_not_known() {
    let (program, _, _) = resolve_main_with("", &[("Extra", "pub fn g() -> String { 2 }")]);
    let types = check_program(&program);
    assert_eq!(types.diags.len(), 1);
    assert!(KnownTypes::new(&program, &types).is_none());
}
