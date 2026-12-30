//! The C emitted for small programs, checked by snapshot.

mod common;

use std::collections::HashMap;

use common::{PRELUDE, to_c, to_c_built};

fn c_of(src: &str) -> String {
    to_c(&format!("{PRELUDE}{src}"))
        .unwrap_or_else(|e| panic!("{e:#?}"))
        .main
}

#[test]
fn loops_and_arithmetic() {
    insta::assert_snapshot!(c_of(
        r##"
fn sum(n: Int, acc: Int) -> Int {
  if n == 0 { acc } else { sum(n - 1, acc + n / 2) }
}

fn main() { print(Int.to_string(sum(10, 0))) }
"##
    ));
}

#[test]
fn enums_lists_and_matching() {
    insta::assert_snapshot!(c_of(
        r##"
enum Shape {
  Circle(Float)
  Empty
}

fn count(xs: List[Shape]) -> Int {
  xs match {
    [] -> 0
    [Circle(_), ..rest] -> 1 + count(rest)
    [Empty, ..rest] -> count(rest)
  }
}

fn main() { print("#{count([Circle(1.0), Empty])}") }
"##
    ));
}

/// The copies of `turn` for `String` and `List[Int]` are one C function, since both types are
/// references. The copy for `Int` is another one.
#[test]
fn copies_of_a_generic_function() {
    insta::assert_snapshot!(c_of(
        r##"
fn turn[A](n: Int, x: A, y: A) -> A {
  if n == 0 { x } else { turn(n - 1, y, x) }
}

fn main() {
  print(turn(2, "a", "b"))
  _ = turn(2, [1], [])
  _ = turn(2, 1, 2)
}
"##
    ));
}

/// A call whose results the function returns is a `return` of the call.
#[test]
fn functions_with_several_results() {
    insta::assert_snapshot!(c_of(
        r##"
fn even(n: Int, s: String) -> Option[String] {
  if n == 0 { Some(s) } else { odd(n - 1, s) }
}

fn odd(n: Int, s: String) -> Option[String] {
  if n == 0 { None } else { even(n - 1, s) }
}

fn main() {
  even(100001, "a") match {
    Some(s) -> print(s)
    None    -> print("odd")
  }
}
"##
    ));
}

#[test]
fn closures_and_handlers() {
    insta::assert_snapshot!(c_of(
        r##"
effect Ask {
  fn ask() -> Int
}

handler Fixed(n: Int): Ask {
  init { Self(n: 2) }
  release { print("bye") }
  fn ask() { self.n }
}

fn twice(f: fn(Int) -> Int, x: Int) -> Int { f(f(x)) }

fn main() {
  with Fixed() {
    ask <- Ask
    k = ask.ask()
    print("#{twice(|x| x * k, 3)}")
  }
}
"##
    ));
}

#[test]
fn failures_and_constants() {
    insta::assert_snapshot!(c_of(
        r##"
error Missing(key: String)

const DEFAULT = "none"

fn find(key: String) -> String fails Missing {
  if key == "" { fail Missing(key:) }
  key
}

fn main() {
  print(find("a") escape { Missing(_) -> DEFAULT })
  print(find(""))
}
"##
    ));
}

#[test]
fn suspending_functions_and_tasks() {
    let src = r##"
effect Clock {
  suspend fn sleep(ms: Int) -> Int
}

handler Instant: Clock {
  fn sleep(ms) { ms + 1 }
}

fn nap(ms: Int) -> Int uses { Clock } {
  clock <- Clock
  n = clock.sleep(ms)
  n + ms
}

fn main() -> () uses { Async } {
  with Instant {
    total = with tasks = Tasks() {
      a = tasks.start(|| nap(1))
      nap(2) + a.join()
    }
    print("#{total}")
  }
}
"##;
    let c = to_c_built(&format!("import Std.Task.{{Task, Tasks}}\n{PRELUDE}{src}"))
        .unwrap_or_else(|e| panic!("{e:#?}"))
        .main;
    // Only the functions of the program: what it reaches of the bundled sources is long.
    let own = ["main", "nap", "Instant"];
    let of_program: Vec<&str> = c
        .split("\n/* ")
        .skip(1)
        .filter(|f| {
            let name = f.split(" */").next().unwrap_or("");
            own.contains(&name.split(['.', '$', '[']).next().unwrap_or(""))
        })
        .collect();
    insta::assert_snapshot!(normalize_ids(&of_program.join("\n/* ")));
}

/// Renumbers module-wide sequential C ids (`e<N>_*`, `em_d<N>`, `em_k<N>`, `em_n<N>`) in order of
/// first appearance outside string/char literals and block comments, so changes in bundled sources
/// do not shift the snapshot of the program's own functions.
fn normalize_ids(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut fns: HashMap<&str, usize> = HashMap::new();
    let mut descs: HashMap<&str, usize> = HashMap::new();
    let mut closures: HashMap<&str, usize> = HashMap::new();
    let mut nullaries: HashMap<&str, usize> = HashMap::new();

    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        // String or char literal: copy verbatim, respecting backslash escapes.
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push_str(&src[start..i]);
            continue;
        }
        // Block comment: copy verbatim.
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
            }
            out.push_str(&src[start..i]);
            continue;
        }
        // C identifier token.
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &src[start..i];
            if let Some(rest) = ident.strip_prefix('e')
                && let Some((digits, tail)) = rest.split_once('_')
                && !digits.is_empty()
                && digits.bytes().all(|d| d.is_ascii_digit())
            {
                let next = fns.len();
                let id = *fns.entry(digits).or_insert(next);
                out.push('e');
                out.push_str(&id.to_string());
                out.push('_');
                out.push_str(tail);
            } else if let Some(digits) = ident.strip_prefix("em_d")
                && !digits.is_empty()
                && digits.bytes().all(|d| d.is_ascii_digit())
            {
                let next = descs.len();
                let id = *descs.entry(digits).or_insert(next);
                out.push_str("em_d");
                out.push_str(&id.to_string());
            } else if let Some(digits) = ident.strip_prefix("em_k")
                && !digits.is_empty()
                && digits.bytes().all(|d| d.is_ascii_digit())
            {
                let next = closures.len();
                let id = *closures.entry(digits).or_insert(next);
                out.push_str("em_k");
                out.push_str(&id.to_string());
            } else if let Some(digits) = ident.strip_prefix("em_n")
                && !digits.is_empty()
                && digits.bytes().all(|d| d.is_ascii_digit())
            {
                let next = nullaries.len();
                let id = *nullaries.entry(digits).or_insert(next);
                out.push_str("em_n");
                out.push_str(&id.to_string());
            } else {
                out.push_str(ident);
            }
            continue;
        }
        // Any other single UTF-8 char.
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[test]
fn normalize_ids_renumbers_tokens_without_touching_literals_or_comments() {
    let input = r#"/* e99_foo em_d42 */
static void e193_main_sm(void) {
  em_ref a = em_alloc(&em_d101, 2);
  em_ref b = ((em_ref)&em_k40);
  em_ref c = ((em_ref)&em_n5);
  em_frame_new(&em_d101, e193_main_resume, 0, 1);
  e18_nap(1);
  em_drop(a);
  const char *s = "e193_main_sm em_d101 \"em_k40\"";
}"#;
    let expected = r#"/* e99_foo em_d42 */
static void e0_main_sm(void) {
  em_ref a = em_alloc(&em_d0, 2);
  em_ref b = ((em_ref)&em_k0);
  em_ref c = ((em_ref)&em_n0);
  em_frame_new(&em_d0, e0_main_resume, 0, 1);
  e1_nap(1);
  em_drop(a);
  const char *s = "e193_main_sm em_d101 \"em_k40\"";
}"#;
    assert_eq!(normalize_ids(input), expected);
}

/// A left shift by 31 still fits the fast path for an Int. The shift
/// itself uses the unsigned type, and a variable amount still needs checks.
#[test]
fn constant_and_variable_shift_amounts() {
    let src = r#"@export(c, "shifts")
fn shifts(n: Int, amount: Int) -> Int {
  Int.shift_left(n, 31) + Int.shift_left(n, amount)
}
fn main() {}
"#;
    let c = to_c_built(src).unwrap_or_else(|e| panic!("{e:#?}")).main;
    assert!(
        c.lines()
            .any(|line| line.contains("(uint32_t)") && line.contains(" << 31")),
        "{c}"
    );
    assert!(c.contains("em_ishl("), "{c}");
}
