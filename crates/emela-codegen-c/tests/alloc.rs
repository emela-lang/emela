//! The allocator of the C runtime: size-class bins for fixed-size objects, the static empty
//! evidence table, and the allocation statistics that a `-DEMELA_ALLOC_STATS` build prints.
//!
//! The bins are checked from C, because what they guarantee (a block of one size class coming
//! back for the next object of that class, and not for one of another class) is not visible from
//! Emela. The statistics are checked through a compiled Emela program, because the contract with
//! the benchmark harness is the text on standard error.

mod common;

use std::process::{Command, Output};
use std::time::Duration;

use common::{
    PRELUDE, build_and_run, cc, out_dir, run_with_timeout, to_c, to_c_with_laws, write_runtime,
};
use emela_codegen_c::RUNTIME_C_FILE;

/// Checks the bins and the empty evidence table. It allocates and frees through the runtime
/// itself, then ends with `em_exit`, whose leak check (the runtime is compiled with
/// `-DEMELA_LEAK_CHECK`) must find nothing live.
const RUNTIME_TEST: &str = r#"
#include <stdio.h>

#include "emela_runtime.h"

const em_scheduler *const em_sched = NULL;

static int failures = 0;

static void check(int ok, const char *what) {
  if (!ok) {
    fprintf(stderr, "check failed: %s\n", what);
    failures++;
  }
}

/* Wider than a bin (16 + 40 * 8 = 336 bytes). */
static const uint8_t big_refs[40] = {0};
static const em_desc big_desc = {EM_KIND_FIELDS, 40, 0, -1, "big", NULL, big_refs};

/* A neighbour of the cons cell's class that malloc may serve from the same bucket. */
static const uint8_t trio_refs[3] = {0};
static const em_desc trio_desc = {EM_KIND_FIELDS, 3, 0, -1, "trio", NULL, trio_refs};

/* References in all slots but the second. */
static const uint8_t mixed_refs[4] = {1, 0, 1, 1};
static const em_desc mixed_desc = {EM_KIND_FIELDS, 4, 0, -1, "mixed", NULL, mixed_refs};

/* Moves the box in slot 2 out of a cell that is held once or twice. */
static void take_apart(bool shared) {
  int64_t live = em_live;
  em_ref cell = em_alloc(&mixed_desc, 4);
  for (int i = 0; i < 4; i++) {
    cell->slots[i] = (em_word){.i = i};
    if (mixed_refs[i]) cell->slots[i] = (em_word){.p = em_box((em_word){.i = i})};
  }
  if (shared) em_dup(cell);
  em_ref moved = cell->slots[2].p;
  em_unpack(cell, 2);
  if (shared) {
    check(moved->hdr.u.h.rc == 2, "the slot and the caller each have a reference");
    check(cell->hdr.u.h.rc == 1 && em_live == live + 4, "the rest of the cell stays");
    em_drop(cell);
  }
  check(moved->hdr.u.h.rc == 1 && moved->slots[0].i == 2, "what was moved is the caller's");
  check(em_live == live + 1, "and all that is left");
  em_drop(moved);
}

int main(void) {
  /* The empty evidence table is one static object: never counted, never freed. */
  em_ref e1 = em_ev_new(NULL, 0);
  em_ref e2 = em_ev_new(NULL, 0);
  check(e1 == e2, "an empty evidence table is the same static object");
  check(e1->hdr.u.h.rc == 0, "the empty evidence table is static data");
  check(e1->slots[0].l == 0, "the empty evidence table has no bindings");
  em_drop(e1);
  check(e1->hdr.u.h.rc == 0, "dropping static data leaves it alone");

  /* Extending it copies nothing, and the binding is found. */
  em_ref ev = em_ev_new(e1, 1);
  em_ev_set(ev, 1, 0, 7, NULL);
  check(ev != e1, "extending an empty table allocates");
  check(ev->slots[0].l == 1, "the table has one binding");
  check(em_ev_lookup(ev, 7) == NULL, "the binding is found");
  em_drop(ev);
  em_drop(e2);

  /* A fixed-size object comes back from the bin of its class, most recently freed first. */
  em_ref a = em_alloc(&em_desc_cons_val, 2);
  em_ref b = em_alloc(&em_desc_cons_val, 2);
  check(a != b, "two live blocks differ");
  a->slots[0].i = 1;
  a->slots[1].p = NULL;
  b->slots[0].i = 2;
  b->slots[1].p = NULL;
  em_free(a);
  em_free(b);
  em_ref c = em_alloc(&em_desc_cons_val, 2);
  check(c == b, "the most recently freed block comes back first");
  em_free(c);
  c = em_alloc(&em_desc_cons_val, 2);
  check(c == b, "and the one freed before it next");
  em_free(c);

  /* A request of another class does not take a block of this one: the classes are slots, not
   * whatever buckets malloc uses. */
  em_ref two = em_alloc(&em_desc_cons_val, 2);
  em_free(two);
  em_ref three = em_alloc(&trio_desc, 3);
  check(three != two, "a three-slot object does not take a two-slot block");
  three->slots[2].i = 7;
  em_free(three);
  em_ref one = em_alloc(&em_desc_box_val, 1);
  check(one != two, "a one-slot object does not take a two-slot block");
  one->slots[0].i = 3;
  em_ref again = em_alloc(&em_desc_cons_val, 2);
  check(again == two, "the two-slot block is still in its own bin");
  em_free(again);
  em_free(one);

  /* Objects over 256 bytes take malloc and are freed (a wrong free shows under ASan). */
  em_ref big = em_alloc(&big_desc, 40);
  for (int i = 0; i < 40; i++) big->slots[i].i = i;
  check(big->slots[39].i == 39, "a block over 256 bytes is writable");
  em_free(big);

  /* A whole list is released through the bins, without recursion. */
  em_ref list = NULL;
  for (int i = 0; i < 1000; i++) {
    em_ref cell = em_alloc(&em_desc_cons_val, 2);
    cell->slots[0].i = i;
    cell->slots[1].p = list;
    list = cell;
  }
  em_drop(list);

  /* `em_box_ref` owns the reference in slot 0: an extra `em_dup` keeps both boxes alive until
   * the second `em_drop`, which releases the outer and inner boxes together. */
  int64_t live_before = em_live;
  em_ref inner = em_box((em_word){.l = 42});
  em_ref outer = em_box_ref((em_word){.p = inner});
  check(em_live == live_before + 2, "outer and inner boxes are both live");
  em_dup(outer);
  em_drop(outer);
  check(em_live == live_before + 2, "one reference keeps both boxes alive");
  check(outer->slots[0].p == inner && inner->slots[0].l == 42, "inner value stays readable");
  em_drop(outer);
  check(em_live == live_before, "final drop releases both the outer and inner boxes");

  take_apart(false);
  take_apart(true);

  if (failures != 0) return 1;
  /* The leak check runs here: 99 if any allocation is still live. */
  return em_exit(NULL);
}
"#;

/// Builds a C program against the runtime and runs it, with the leak check compiled in. The
/// program need not reach `em_exit`, so that a test can check how it failed.
fn run_c_output(name: &str, main_c: &str) -> Output {
    let cc = cc().expect("checked by the caller");
    let dir = out_dir(name);
    std::fs::write(dir.join("main.c"), main_c).unwrap();
    write_runtime(&dir);
    let built = Command::new(cc)
        .args([
            "-std=c11",
            "-fno-strict-aliasing",
            "-pthread",
            "-I.",
            "-O1",
            "-DEMELA_LEAK_CHECK",
            "-o",
            "main",
            "main.c",
            RUNTIME_C_FILE,
            "-lm",
        ])
        .current_dir(&dir)
        .output()
        .expect("cannot start cc");
    assert!(
        built.status.success(),
        "cc failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(dir.join("main"));
    command.env_remove("EMELA_LEAK_CHECK").current_dir(&dir);
    run_with_timeout(command, Duration::from_secs(120)).expect("the program timed out")
}

/// Builds a C program against the runtime and runs it. The program ends with `em_exit`, so the
/// leak check is part of what it checks.
fn run_c(name: &str, main_c: &str) -> (i32, String, String) {
    let ran = run_c_output(name, main_c);
    (
        ran.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&ran.stdout).into_owned(),
        String::from_utf8_lossy(&ran.stderr).into_owned(),
    )
}

#[test]
fn fixed_size_objects_are_reused_by_size_class() {
    if cc().is_none() {
        return;
    }
    let (code, stdout, stderr) = run_c("alloc-bins", RUNTIME_TEST);
    assert_eq!((code, stdout.as_str(), stderr.as_str()), (0, "", ""));
}

/// The lines of `emela-alloc NAME COUNT` and the last `emela-alloc-total COUNT`, checked against
/// the contract with the benchmark harness: most numerous first, ties by name, and the total is
/// the sum of the counts.
fn check_stats(stderr: &str) -> Vec<(String, u64)> {
    let mut lines: Vec<&str> = stderr.lines().collect();
    let total: u64 = lines
        .pop()
        .expect("a total line")
        .strip_prefix("emela-alloc-total ")
        .expect("the total last")
        .parse()
        .expect("a total");
    let mut counts = Vec::new();
    for line in lines {
        let rest = line
            .strip_prefix("emela-alloc ")
            .unwrap_or_else(|| panic!("a name and a count, not {line:?}"));
        let (name, count) = rest.rsplit_once(' ').expect("a name and a count");
        counts.push((name.to_owned(), count.parse::<u64>().expect("a count")));
    }
    let sum: u64 = counts.iter().map(|(_, n)| n).sum();
    assert_eq!(total, sum, "the total is the sum of the counts");
    for pair in counts.windows(2) {
        assert!(
            pair[0].1 > pair[1].1 || (pair[0].1 == pair[1].1 && pair[0].0 < pair[1].0),
            "the report is by count, and ties by name: {pair:?}"
        );
    }
    counts
}

#[test]
fn ascii_case_conversion_allocates_only_its_result() {
    // `String.to_ascii_lowercase` and `to_ascii_uppercase` copy the bytes once: one String and
    // nothing else, not the list of code points, the list of one-character strings and the Some
    // of `from_code_point` that a conversion written with those builtins allocates.
    if cc().is_none() {
        return;
    }
    let src = format!(
        r#"{PRELUDE}
fn main() {{
  print(String.to_ascii_lowercase("aAzZ éÄß 日本語 🙂aZ🙂"))
  print(String.to_ascii_uppercase("aAzZ éÄß 日本語 🙂aZ🙂"))
}}
"#
    );
    let out = to_c(&src).expect("the program compiles");
    let got = build_and_run(
        &out_dir("ascii-case-alloc"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(got.code, 0, "{}", got.stderr);
    let report: Vec<&str> = got
        .stderr
        .lines()
        .skip_while(|line| !line.starts_with("emela-alloc "))
        .collect();
    assert!(!report.is_empty(), "a report");
    let counts = check_stats(&report.join("\n"));
    let count = |n: &str| counts.iter().find(|(name, _)| name == n).map(|(_, c)| *c);
    assert_eq!(count("String"), Some(2), "one String per conversion");
    assert_eq!(count("cons"), None, "no list is built");
    assert_eq!(count("Some"), None, "no Option is built");
}

#[test]
fn a_three_part_interpolation_allocates_one_string() {
    // Three pieces are one `concat`: the runtime adds up the byte lengths, allocates one String
    // and copies the pieces. A right-associated chain of two `String.append`s would allocate two
    // Strings per iteration. The pieces are parameters, so they are not folded into a constant.
    if cc().is_none() {
        return;
    }
    let src = format!(
        r##"{PRELUDE}
fn go(i: Int, acc: Int, a: String, b: String, c: String) -> Int {{
  if i == 0 {{
    acc
  }} else {{
    s = "#{{a}}#{{b}}#{{c}}"
    go(i - 1, acc + String.byte_size(s), a, b, c)
  }}
}}

fn main() {{
  print(Int.to_string(go(10, 0, "é", "a", "b\u{{0}}")))
}}
"##
    );
    let out = to_c(&src).expect("the program compiles");
    let got = build_and_run(
        &out_dir("concat-alloc"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert_eq!(
        got.stdout, "50\n",
        "the byte length of the pieces, ten times"
    );
    let report: Vec<&str> = got
        .stderr
        .lines()
        .skip_while(|line| !line.starts_with("emela-alloc "))
        .collect();
    assert!(!report.is_empty(), "a report");
    let counts = check_stats(&report.join("\n"));
    let count = |n: &str| counts.iter().find(|(name, _)| name == n).map(|(_, c)| *c);
    // One concat per iteration and one `Int.to_string` for the result.
    assert_eq!(count("String"), Some(11), "one String per concat");
    assert_eq!(count("cons"), None, "no list is built");
}

/// The string builder law turns the append chain into the same one concat that interpolation
/// builds: ten iterations allocate ten Strings for the concat instead of twenty for two appends,
/// plus one for `Int.to_string` in either case.
#[test]
fn a_fused_append_chain_allocates_one_string_per_concat() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        r#"{PRELUDE}
fn go(i: Int, acc: Int, a: String, b: String, c: String) -> Int {{
  if i == 0 {{
    acc
  }} else {{
    s = String.append(String.append(a, b), c)
    go(i - 1, acc + String.byte_size(s), a, b, c)
  }}
}}

fn main() {{
  print(Int.to_string(go(10, 0, "é", "a", "b")))
}}
"#
    );
    let run_with = |name: &str, laws: emela_core::opt::fusion::Laws| {
        let out = to_c_with_laws(&src, laws).expect("the program compiles");
        let got = build_and_run(&out_dir(name), &out, &["-O1", "-DEMELA_ALLOC_STATS"]);
        assert_eq!(got.code, 0, "{}", got.stderr);
        assert_eq!(got.stdout, "40\n", "4 bytes per iteration, ten times");
        let report: Vec<&str> = got
            .stderr
            .lines()
            .skip_while(|line| !line.starts_with("emela-alloc "))
            .collect();
        assert!(!report.is_empty(), "a report");
        let counts = check_stats(&report.join("\n"));
        counts
            .iter()
            .find(|(name, _)| name == "String")
            .map(|(_, c)| *c)
    };

    let mut law = emela_core::opt::fusion::Laws::none();
    law.string_concat = true;
    assert_eq!(
        run_with("concat-chain-fused", law),
        Some(11),
        "one String per concat and one for the result"
    );
    assert_eq!(
        run_with(
            "concat-chain-unfused",
            emela_core::opt::fusion::Laws::none()
        ),
        Some(11),
        "one String per iteration: the second append consumes the first one's String and grows \
         it in place (`em_string_concat_owned`), and one for the result"
    );
}

/// A loop that adds to the end of a string keeps one String, which grows in place, whichever of the
/// two dies first.
#[test]
fn an_append_loop_allocates_its_accumulator_once() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        r##"{PRELUDE}
fn two_pieces(acc: String, piece: String, n: Int) -> String {{
  if n == 0 {{ acc }} else {{ two_pieces("#{{acc}}#{{piece}}", piece, n - 1) }}
}}

fn three_pieces(acc: String, piece: String, n: Int) -> String {{
  if n == 0 {{ acc }} else {{ three_pieces("#{{acc}},#{{piece}}", piece, n - 1) }}
}}

fn piece_first(piece: String, acc: String, n: Int) -> String {{
  if n == 0 {{ acc }} else {{ piece_first(Int.to_string(n), "#{{acc}},#{{piece}}", n - 1) }}
}}

fn main() {{
  print(two_pieces("a", "b", 3))
  print(three_pieces("a", "b", 3))
  print(piece_first("b", "a", 1000) |> String.starts_with("a,b,1000,999,") |> Bool.to_string)
}}
"##
    );
    let out =
        to_c_with_laws(&src, emela_core::opt::fusion::Laws::none()).expect("the program compiles");
    let got = build_and_run(
        &out_dir("append-loop-alloc"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert_eq!(got.stdout, "abbb\na,b,b,b\nTrue\n");
    let report = got.stderr.find("emela-alloc ").expect("a report");
    let counts = check_stats(&got.stderr[report..]);
    let strings = counts.iter().find(|(name, _)| name == "String");
    // The first step of each loop copies the literal, and 1,000 pieces are strings themselves.
    assert_eq!(strings.map(|(_, c)| *c), Some(1003));
}

#[test]
fn concat_with_at_most_one_nonempty_part_allocates_nothing() {
    // An empty piece copies nothing. With at most one non-empty piece the result is a reference
    // to that piece, as `em_string_append` returns the other side when one is empty, so the
    // concatenation allocates no String at all.
    if cc().is_none() {
        return;
    }
    let src = format!(
        r##"{PRELUDE}
fn go(i: Int, e: String) -> Int {{
  if i == 0 {{
    0
  }} else {{
    s = "#{{e}}#{{e}}#{{e}}"
    go(i - 1, e) + String.byte_size(s)
  }}
}}

fn main() {{
  print(Int.to_string(go(10, "")))
}}
"##
    );
    let out = to_c(&src).expect("the program compiles");
    let got = build_and_run(
        &out_dir("concat-empty-alloc"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert_eq!(got.stdout, "0\n");
    let report: Vec<&str> = got
        .stderr
        .lines()
        .skip_while(|line| !line.starts_with("emela-alloc "))
        .collect();
    assert!(!report.is_empty(), "a report");
    let counts = check_stats(&report.join("\n"));
    let count = |n: &str| counts.iter().find(|(name, _)| name == n).map(|(_, c)| *c);
    // Only `Int.to_string(0)` makes a String.
    assert_eq!(count("String"), Some(1), "empty pieces allocate no String");
}

/// The runtime takes a record with many references apart, whether it is held once or `main` still
/// holds it.
#[test]
fn a_record_with_many_references_is_taken_apart_in_a_call() {
    // The evaluation at compile time gives up on so many steps.
    // Five references (40 bytes) stay heap-allocated beyond the inline mixed-ref value threshold,
    // exercising `em_unpack`.
    let src = format!(
        r##"{PRELUDE}
type Parts(a: String, b: String, c: String, d: String, e: String)

fn turned(p: Parts, n: Int) -> Parts {{
  if n == 0 {{ p }} else {{ turned(Parts(p.b, p.c, p.d, p.e, "#{{p.a}}"), n - 1) }}
}}

fn last(p: Parts, n: Int) -> String {{
  if n == 0 {{ p.c }} else {{ last(turned(p, 1), n - 1) }}
}}

fn main() {{
  p = turned(Parts("a", "b", "c", "d", "e"), 100000)
  print(last(p, 0))
  print(last(p, 100001))
  print("#{{p.a}}#{{p.b}}#{{p.c}}#{{p.d}}#{{p.e}}")
}}
"##
    );
    let out = to_c(&src).expect("the program compiles");
    assert!(out.main.contains(" em_unpack("), "{}", out.main);
    if cc().is_none() {
        return;
    }
    let got = build_and_run(&out_dir("unpack-call"), &out, &["-O1"]);
    assert_eq!((got.code, got.stderr.as_str()), (0, ""));
    assert_eq!(got.stdout, "c\nd\nabcde\n");
}

#[test]
fn showing_a_list_joins_with_em_string_join() {
    // Structural `show$List` builds a `List[String]` and hands it to the shared `show$ListJoin`
    // helper (`em_string_join`), rather than calling `em_string_concat` per element (#960).
    let src = format!(
        r##"{PRELUDE}
fn main() {{
  xs = List.range(0, 100)
  empty: List[Int] = []
  print(Int.to_string(String.byte_size("#{{empty}}")))
  print(Int.to_string(String.byte_size("#{{xs}}")))
}}
"##
    );
    let out = to_c(&src).expect("the program compiles");
    assert!(
        out.main.contains("show_ListJoin(") && out.main.contains("em_string_join("),
        "expected show$List to use the shared show$ListJoin / em_string_join path"
    );
    let body_start = out
        .main
        .find("/* show$List[Int] */")
        .expect("show$List[Int] definition");
    let body_end = out.main[body_start..]
        .find("\n}\n")
        .map(|i| body_start + i)
        .expect("end of show$List[Int]");
    assert!(
        !out.main[body_start..body_end].contains("em_string_concat("),
        "show$List[Int] should not concatenate strings inside its loop:\n{}",
        &out.main[body_start..body_end]
    );
    if cc().is_none() {
        return;
    }
    let got = build_and_run(&out_dir("show-list-join"), &out, &["-O1"]);
    assert_eq!(got.code, 0, "{}", got.stderr);
    // "[]" is 2 bytes; List.range(0, 100) is 10*1 + 90*2 + 99*2 + 2 = 390 bytes.
    assert_eq!(got.stdout, "2\n390\n");
}

#[test]
fn alloc_stats_are_reported_in_a_measurement_build() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        r#"{PRELUDE}
effect Name {{
  fn name() -> String
}}

handler Res: Name {{
  init {{ Self }}
  fn name() {{ "res" }}
}}

fn main() {{
  xs = List.range(1, 4)
  sum = List.fold(xs, 0, |acc, x| acc + x)
  dbg(Int.to_string(sum + List.length(xs)))
  with Res() {{
    name <- Name
    dbg(name.name())
  }}
}}
"#
    );
    let out = to_c(&src).expect("the program compiles");
    // A normal build has neither the table nor a call in `em_alloc`, so it cannot report.
    let quiet = build_and_run(&out_dir("alloc-stats-quiet"), &out, &["-O1"]);
    assert_eq!(quiet.code, 0, "{}", quiet.stderr);
    assert!(
        !quiet.stderr.lines().any(|l| l.starts_with("emela-alloc")),
        "a normal build reports nothing: {:?}",
        quiet.stderr
    );
    let got = build_and_run(
        &out_dir("alloc-stats"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(got.code, 0, "{}", got.stderr);
    // The program's own output on standard error comes first, then the report, at exit.
    let (head, report) = got.stderr.split_once("\nemela-alloc ").expect("a report");
    let report = format!("emela-alloc {report}");
    assert_eq!(head, "\"9\"\n\"res\"");
    let counts = check_stats(&report);
    let count = |n: &str| counts.iter().find(|(name, _)| name == n).map(|(_, c)| *c);
    assert!(count("cons").is_some(), "a list allocates cons cells");
    assert!(count("String").is_some());
    // The empty evidence tables that `List.fold` builds are the static singleton, not
    // allocations, so no `evidence` line appears.
    assert_eq!(count("evidence"), None);
}

/// An allocation larger than the address-space limit ends the program in `em_out_of_memory`,
/// which reports it and aborts. This fixes what the current implementation does, not a promise of
/// the language: `[dyn.memory]` leaves the behaviour of an allocation failure to the
/// implementation, so only the message and that it ends abnormally are checked here.
///
/// Linux only: macOS accepts `RLIMIT_AS` but does not enforce it, so the 1 TiB request succeeds
/// there and the program exits normally.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn an_allocation_failure_ends_the_program() {
    use std::os::unix::process::ExitStatusExt;

    if cc().is_none() {
        return;
    }
    // 1 << 37 slots of 8 bytes is 1 TiB, and the product stays within size_t, so that malloc
    // fails instead of the size wrapping.
    //
    // A virtual-memory limit well below the request makes the failure follow from the program
    // rather than from the host: without it, a host with vm.overcommit_memory=1 may let the 1 TiB
    // mapping succeed.
    let src = r#"
#include <sys/resource.h>

#include "emela_runtime.h"

static const uint8_t plain[1] = {0};
const em_scheduler *const em_sched = NULL;
static const em_desc huge_desc = {EM_KIND_FIELDS, 1, 0, -1, "huge", NULL, plain};

int main(void) {
  struct rlimit limit = {(rlim_t)256 << 20, (rlim_t)256 << 20};
  if (setrlimit(RLIMIT_AS, &limit) != 0) return 2;
  em_alloc(&huge_desc, (size_t)1 << 37);
  return em_exit(NULL);
}
"#;
    let ran = run_c_output("alloc-out-of-memory", src);
    assert_eq!(
        String::from_utf8_lossy(&ran.stderr),
        "emela: out of memory\n",
        "the message, and nothing else: the leak check does not run on this path"
    );
    assert_eq!(ran.status.signal(), Some(6), "the program aborts");
}

/// Perceus reuse specialization (PLDI 2021 §3.3): when a reused heap cell keeps the same
/// descriptor and one or more slots hold their original unpacked views, the emitted C splits
/// `if (EM_LIKELY(cell != NULL))` and writes only the changed slots on the fast path.
#[test]
fn perceus_reuse_elides_unchanged_fields_on_tree_and_list_updates() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        "{PRELUDE}{}",
        r##"
enum Tree {
  Leaf
  Node(key: Int, label: String, left: Tree, right: Tree)
}

fn insert_tree(t: Tree, k: Int, v: String) -> Tree {
  t match {
    Leaf -> Node(key: k, label: v, left: Leaf, right: Leaf)
    Node(key:, label:, left:, right:) -> {
      if k < key {
        Node(key:, label:, left: insert_tree(left, k, v), right:)
      } else {
        if k > key {
          Node(key:, label:, left:, right: insert_tree(right, k, v))
        } else {
          Node(key:, label: v, left:, right:)
        }
      }
    }
  }
}

fn sum_labels(t: Tree) -> Int {
  t match {
    Leaf -> 0
    Node(key:, label:, left:, right:) -> key + String.byte_size(label) + sum_labels(left) + sum_labels(right)
  }
}

fn keep_positive(xs: List[Int]) -> List[Int] {
  xs match {
    [] -> []
    [x, ..rest] -> if x > 0 { [x, ..keep_positive(rest)] } else { keep_positive(rest) }
  }
}

fn bump_nth(xs: List[Int], n: Int) -> List[Int] {
  xs match {
    [] -> []
    [x, ..rest] -> if n == 0 { [x + 10, ..rest] } else { [x, ..bump_nth(rest, n - 1)] }
  }
}

fn build_tree(i: Int, t: Tree) -> Tree {
  if i == 0 {
    t
  } else {
    key = (i * 7) % 15
    build_tree(i - 1, insert_tree(t, key, String.append("k", Int.to_string(i))))
  }
}

fn churn_tree(i: Int, t: Tree) -> Tree {
  if i == 0 {
    t
  } else {
    key = (i * 7) % 15
    churn_tree(i - 1, insert_tree(t, key, String.append("u", Int.to_string(i))))
  }
}

fn main() {
  # Build 15 unique keys, then update existing keys 40 times in place.
  t0 = build_tree(15, Leaf)
  t1 = churn_tree(40, t0)
  # Retain `t1` across another update so the shared (`cell == NULL`) slow path runs too.
  t2 = insert_tree(t1, 7, String.append("shared-", "7"))

  # List cons reuse: unchanged head (`keep_positive`, `bump_nth` recursive branch) and unchanged
  # tail (`bump_nth` base branch), both uniquely owned and shared.
  xs = List.map(List.range(-5, 6), |i| i)
  ys = keep_positive(xs)
  zs = bump_nth(ys, 2)
  zs_shared = bump_nth(zs, 0)

  print("#{sum_labels(t1)} #{sum_labels(t2)} #{List.length(zs)} #{List.length(zs_shared)}")
}
"##
    );
    let out = to_c(&src).expect("the program compiles");

    // Inspect `insert_tree`: every reuse site must split `if (EM_LIKELY(... != NULL))` and write
    // only the single changed slot on the fast path instead of all 4 slots.
    let start = out
        .main
        .find("/* insert_tree */")
        .expect("insert_tree definition");
    let end = out.main[start..]
        .find("\n}\n")
        .map(|i| start + i)
        .expect("end of insert_tree");
    let insert_body = &out.main[start..end];
    let fast_splits: Vec<&str> = insert_body.split("if (EM_LIKELY(").skip(1).collect();
    assert!(
        fast_splits.len() >= 3,
        "expected >= 3 reuse specialization splits in insert_tree:\n{insert_body}"
    );
    for split in &fast_splits {
        let (fast_arm, rest) = split.split_once("} else {").expect("fast/slow split");
        let slow_arm = rest
            .split_once("\n    }")
            .or_else(|| rest.split_once("\n      }"))
            .map_or(rest, |(a, _)| a);
        assert_eq!(
            fast_arm.matches("EM_SET_SLOT(").count(),
            1,
            "expected only 1 changed slot store on fast path:\n{fast_arm}"
        );
        assert!(
            !fast_arm.contains("->hdr.desc"),
            "same-descriptor reuse should skip descriptor write:\n{fast_arm}"
        );
        assert_eq!(
            slow_arm.matches("EM_SET_SLOT(").count(),
            4,
            "expected all 4 slot stores on slow path:\n{slow_arm}"
        );
    }

    // Inspect `keep_positive` and `bump_nth`: cons reuse splits and writes only 1 slot on fast path.
    for fn_name in ["keep_positive", "bump_nth"] {
        let s = out
            .main
            .find(&format!("/* {fn_name} */"))
            .unwrap_or_else(|| panic!("{fn_name} definition"));
        let e = out.main[s..]
            .find("\n}\n")
            .map(|i| s + i)
            .expect("end of fn");
        let body = &out.main[s..e];
        let splits: Vec<&str> = body.split("if (EM_LIKELY(").skip(1).collect();
        assert!(
            !splits.is_empty(),
            "expected reuse split in {fn_name}:\n{body}"
        );
        for split in splits {
            let (fast_arm, _) = split.split_once("} else {").expect("fast/slow split");
            assert_eq!(
                fast_arm.matches("EM_SET_SLOT(").count(),
                1,
                "expected only 1 changed cons slot store on fast path in {fn_name}:\n{fast_arm}"
            );
        }
    }

    // Run plain `-O1` and ASan/UBSan `-O0` with `EMELA_LEAK_CHECK=1`.
    let checked = common::run_c("perceus-reuse-spec", &out);
    assert_eq!(checked.code, 0, "{}", checked.stderr);
    assert!(checked.stderr.is_empty(), "{}", checked.stderr);

    // Verify 0 extra `Node` allocations during the 40 in-place updates of the 15-node tree
    // (only the 15 initial nodes + at most depth-many nodes for the single shared `t2` update).
    let stats_run = build_and_run(
        &out_dir("perceus-reuse-spec-stats"),
        &out,
        &["-O1", "-DEMELA_ALLOC_STATS"],
    );
    assert_eq!(stats_run.code, 0, "{}", stats_run.stderr);
    assert_eq!(stats_run.stdout, checked.stdout);
    let report: Vec<&str> = stats_run
        .stderr
        .lines()
        .skip_while(|line| !line.starts_with("emela-alloc "))
        .collect();
    let counts = check_stats(&report.join("\n"));
    let node_allocs = counts
        .iter()
        .find(|(name, _)| name == "Node")
        .map_or(0, |(_, c)| *c);
    assert!(
        node_allocs <= 30,
        "expected <= 30 Node allocations (15 initial + shared path), got {node_allocs}:\n{}",
        stats_run.stderr
    );
}

/// Regression for PR #1606 + #1624: `em_string_concat_owned` must handle short strings allocated
/// in the slab/bin pool (`<= EM_STR_BIN_MAX` slots) without passing them to `EM_USABLE_SIZE` or
/// `realloc`, both when growing across slab bin classes and when crossing into `malloc` blocks.
/// Tested WITHOUT ASan (`-O2`, where slabs are active) AND with `common::run_c` (sanitizers +
/// leak check).
#[test]
fn owned_string_concat_grows_across_slab_and_malloc_bins_without_asan() {
    if cc().is_none() {
        return;
    }
    let src = format!(
        r##"{PRELUDE}
fn grow(i: Int, acc: String) -> String {{
  if i == 0 {{
    acc
  }} else {{
    grow(i - 1, "#{{acc}}abcd")
  }}
}}

fn grow_single(i: Int, acc: String) -> String {{
  if i == 0 {{
    acc
  }} else {{
    grow_single(i - 1, "#{{acc}}x")
  }}
}}

fn main() {{
  s1 = grow(100, "a")
  s2 = grow_single(300, "z")
  print(Int.to_string(String.byte_size(s1)))
  print(Int.to_string(String.byte_size(s2)))
  print(Bool.to_string(String.starts_with(s1, "aabcdabcd") && String.ends_with(s1, "abcd")))
  print(Bool.to_string(String.starts_with(s2, "zxxxx") && String.ends_with(s2, "xxxx")))
}}
"##
    );
    let out = to_c(&src).expect("the program compiles");
    assert!(
        out.main.contains("em_string_concat_owned("),
        "expected owned string concat fast path:\n{}",
        out.main
    );
    // Plain -O2 without ASan (slabs enabled) + EMELA_LEAK_CHECK=1 (build_and_run enables it).
    let plain = build_and_run(&out_dir("owned-concat-slab-plain"), &out, &["-O2"]);
    assert_eq!((plain.code, plain.stderr.as_str()), (0, ""));
    assert_eq!(plain.stdout, "401\n301\nTrue\nTrue\n");

    // Also run under sanitizers + leak check.
    let checked = common::run_c("owned-concat-slab-checked", &out);
    assert_eq!((checked.code, checked.stderr.as_str()), (0, ""));
    assert_eq!(checked.stdout, "401\n301\nTrue\nTrue\n");
}
