//! Appends that consume their first part (`Builder::owned_append`): what they free and how long a
//! loop of them takes. The strings they give are checked on every target by the corpus program
//! `string_append_owned`. Skipped without `wasmtime`.

use crate::common;

use common::*;
use emela_codegen_wasm::{Entry, compile};
use emela_core::Roots;

/// Runs `src` in 16 MiB of memory, lowered with the Core IR optimisations off, which would evaluate
/// it at compile time.
fn run_unevaluated(name: &str, src: &str) -> Option<Run> {
    wasmtime()?;
    let m = support::try_lower_off(&[("main.emel", src)], Roots::Exported)
        .unwrap_or_else(|e| panic!("lowering failed: {e:#?}"));
    let bytes = compile(&m, &Entry::Main)
        .unwrap_or_else(|e| panic!("WASM compilation failed: {e:#?}"))
        .module;
    wasmparser::validate(&bytes).unwrap_or_else(|e| panic!("the module is not valid: {e}"));
    Some(run_bytes_with_command(&out_dir(name), &bytes, |command| {
        command.args(["-W", "max-memory-size=16777216"]);
        command.args(["-W", "trap-on-grow-failure=n"]);
    }))
}

#[test]
fn an_owned_append_frees_what_it_replaces() {
    // Each round makes a string of 400 bytes that moves to larger blocks, and copies of it while it
    // is shared: 50,000 rounds that kept any of them would not fit.
    let Some(run) = run_unevaluated(
        "append-frees",
        r##"
fn append(acc: String, piece: String, n: Int) -> String {
  if n <= 0 { acc } else { append(String.append(acc, piece), piece, n - 1) }
}

fn interpolate(acc: String, piece: String, n: Int) -> String {
  if n <= 0 { acc } else { interpolate("#{acc},#{piece}", piece, n - 1) }
}

fn twice(s: String) -> String { "#{s},#{s}" }

fn rounds(n: Int, total: Int) -> Int {
  if n <= 0 { total } else {
    shared = append("", "0123456789", 40)
    a = append(shared, "x", 1)
    b = interpolate(shared, "x", 1)
    c = twice(shared)
    size = String.byte_size(a) + String.byte_size(b) + String.byte_size(c)
    rounds(n - 1, total + size)
  }
}

fn main() {
  dbg(rounds(50000, 0))
}
"##,
    ) else {
        return;
    };
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "80200000\n");
}

#[test]
fn an_append_loop_is_linear() {
    // A copy of the accumulator per step would move 10^12 bytes and run into the timeout.
    let Some(run) = run_unevaluated(
        "append-linear",
        r##"
effect Piece {
  suspend fn piece(i: Int) -> String
}

handler Digits: Piece {
  fn piece(i) { Int.to_string(i % 10) }
}

fn two_pieces(acc: String, i: Int, n: Int) -> Int {
  if i == n { String.byte_size(acc) } else { two_pieces("#{acc}#{i % 10}", i + 1, n) }
}

# The piece is dropped before the accumulator.
fn three_pieces(piece: String, acc: String, i: Int, n: Int) -> Int {
  if i == n { String.byte_size(acc) } else {
    three_pieces(Int.to_string(i % 10), "#{acc},#{piece}", i + 1, n)
  }
}

fn suspending(acc: String, i: Int, n: Int) -> Int uses { Piece } {
  if i == n { String.byte_size(acc) } else {
    piece2 <- Piece
    piece = piece2.piece(i)
    suspending("#{acc},#{piece}", i + 1, n)
  }
}

fn main() -> () uses { Async } {
  with Digits {
    dbg(two_pieces("", 0, 1000000))
    dbg(three_pieces("-", "", 0, 1000000))
    dbg(suspending("", 0, 1000000))
    ()
  }
}
"##,
    ) else {
        return;
    };
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "1000000\n2000000\n2000000\n");
}
