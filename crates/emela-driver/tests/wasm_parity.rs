//! The same programs on the JS and the WASM target (spec chapter 16: every target gives the same
//! observable result). Each program uses only the pure language and `dbg`, which both targets
//! write to stderr (JS `console.error`, WASM `wasi:cli/stderr.write-via-stream`), so their output
//! can be compared without host functions.
//!
//! Needs node (`EMELA_JS_HOST` or `node`) and wasmtime (`EMELA_WASMTIME` or `wasmtime`); without
//! wasmtime the tests are skipped with a message, like the C tests without a C compiler.
//!
//! The harness is libtest-mimic (`harness = false`), so each program is a test of its own: the
//! test runner spreads them over the CPUs and over the CI shards, which one test that loops over
//! all of them cannot be.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::OnceLock;

use emela_codegen_wasm::WasmOptions;
use emela_driver::{
    Analysis, CoreJs, CoreWasm, Input, Lower, MemoryFiles, Output, RunOptions, Target,
    js_host_program, run, wasmtime_program,
};
use libtest_mimic::{Arguments, Trial};

fn main() -> ExitCode {
    let mut trials = vec![
        Trial::test("float_binade_boundaries_agree", || {
            float_binade_boundaries_agree();
            Ok(())
        }),
        Trial::test("float_long_exponents_agree", || {
            float_long_exponents_agree();
            Ok(())
        }),
        Trial::test("unsupported_programs_stop_on_wasm", || {
            unsupported_programs_stop_on_wasm();
            Ok(())
        }),
    ];
    for &(name, src) in PROGRAMS {
        trials.push(Trial::test(
            format!("programs_agree_on_js_and_wasm::{name}"),
            move || {
                program_agrees_on_js_and_wasm(name, src);
                Ok(())
            },
        ));
    }
    libtest_mimic::run(&Arguments::from_args(), trials).exit_code()
}

/// Programs that use only the pure language and `dbg`, so both targets must run them the same way.
///
/// `string_graphemes` is skipped unless Node's ICU is Unicode 17.x: the JS target segments with
/// the host's `Intl.Segmenter`, while WASM uses the vendored Unicode 17.0.0 tables (spec 18.1 #18).
const PROGRAMS: &[(&str, &str)] = &[
    // Experimental `option-error-operators`: postfix `!` is a match and `fail`, and `?` an
    // `escape` (`[error.escape]`, `[dyn.order]`); `Result` and its functions and impls.
    (
        "option_error_operators",
        r##"# experimental: option-error-operators
error Timeout derive Eq, Ord, Show

fn find(id: Int) -> Option[Int] {
  if id > 0 { Some(dbg(id * 10)) } else { None }
}

fn both(a: Int, b: Int) -> Option[Int] {
  {
    x = find(a)!
    y = find(b)!
    x + y
  }?
}

fn all_found(ids: List[Int]) -> Option[List[Int]] {
  ids.map(|id| find(id)!)?
}

fn slow(n: Int) -> Int fails Timeout | ParseError {
  if n > 9 { fail Timeout }
  Int.parse("#{n}x")
}

fn main() {
  dbg(both(1, 2))
  dbg(both(0, 2))
  dbg(both(1, 0))
  dbg(all_found([1, 2]))
  dbg(all_found([1, -2, 3]))
  dbg(Int.parse("12")?ParseError?)
  dbg(Int.parse("x")?ParseError?)
  dbg(slow(1)?ParseError? escape { Timeout -> Ok(0) })
  dbg(slow(10)?ParseError? escape { Timeout -> Ok(0) })
  r = Int.parse("7")?ParseError?
  dbg({ r! + 1 }?ParseError?)
  dbg((Result.ok(r), Result.err(r), Result.or(r, 0), Result.is_ok(r), Result.is_err(r)))
  ok: Result[Int, Timeout] = Ok(1)
  err: Result[Int, Timeout] = Err(Timeout)
  dbg((ok < err, ok == err, Ok(2) < ok, err, err!?Timeout?))
  dbg((find(1)!?, find(0)!?))
  dbg(find(0)! escape { Option.Missing -> -1 })
  ()
}
"##,
    ),
    // `[dyn.error]`: the exit code that main returns, after its output (`[target.wasm.output]`).
    (
        "exit_code",
        r#"
import Std.Process.{EXIT_FAILURE, EXIT_SUCCESS, ExitCode}

fn main() -> ExitCode {
  dbg((EXIT_SUCCESS, EXIT_FAILURE, Process.exit_code(255).exit_code_to_int()))
  dbg(EXIT_SUCCESS == Process.exit_code(0))
  Process.exit_code(42)
}
"#,
    ),
    (
        "polymorphic_enum_capability",
        r#"
import Std.Queue.{Queue}

effect Cell[T] {
  fn get() -> T
}

enum Nest[T] {
  End(use Cell[T])
  More(Nest[List[T]])
}

enum Ring[A, B, C, D, E, F, G, H, I] {
  Stop(use Queue[A])
  Step(Ring[B, C, D, E, F, G, H, I, A])
}

handler Seven: Cell[Int] {
  fn get() { 7 }
}

handler Singleton: Cell[List[Int]] {
  fn get() { [42] }
}

fn main() {
  with c = Seven, s = Singleton, q = Queue(4) {
    a = End(c)
    a match {
      End(d) -> { _ = dbg(d.get()) }
      More(_) -> ()
    }
    b: Nest[Int] = More(End(s))
    b match {
      More(End(d)) -> { _ = dbg(d.get()) }
      _ -> ()
    }
    r: Ring[Int, Bool, String, Int, Bool, String, Int, Bool, String] = Stop(q)
    _ = dbg(r)
  }
}
"#,
    ),
    (
        "exit_code_zero",
        r#"
import Std.Process.{EXIT_SUCCESS, ExitCode}

fn main() -> ExitCode {
  EXIT_SUCCESS
}
"#,
    ),
    (
        "exit_code_runtime_number",
        r#"
import Std.Process.{ExitCode}

fn main() -> ExitCode {
  Process.exit_code(130)
}
"#,
    ),
    (
        "exit_code_out_of_range",
        r#"
import Std.Process.{ExitCode}

fn main() -> ExitCode {
  Process.exit_code(256)
}
"#,
    ),
    (
        "exit_code_error",
        r#"
import Std.Process.{ExitCode}

error Usage

fn main() -> ExitCode fails Usage {
  fail Usage
}
"#,
    ),
    (
        "exit_code_discarded",
        r#"
fn main() -> Int {
  2
}
"#,
    ),
    (
        "xorshift",
        r#"
fn next(seed: Int) -> Int {
  s = if seed == 0 { 1831565813 } else { seed }
  a = Int.bit_xor(s, Int.shift_left(s, 13))
  b = Int.bit_xor(a, Int.shift_right_unsigned(a, 17))
  Int.bit_xor(b, Int.shift_left(b, 5))
}

fn main() {
  seeds = [0, 1, -1, 8, 20261013, 0 - 2147483647 - 1, 2147483647]
  dbg(List.map(seeds, next))
  dbg(List.map(seeds, |seed| next(next(next(seed))) % 1000))
}
"#,
    ),
    (
        "integers",
        r#"
fn fib(n: Int) -> Int {
  if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}
fn main() {
  dbg(fib(10))
  dbg(2 + 3 * 4)
  dbg(7 / 2)
  dbg(7 % 2)
  dbg(-7 / 2)
  dbg(-7 % 2)
  dbg(1 == 1)
  dbg(1 != 1)
  dbg(1 < 2)
}
"#,
    ),
    (
        "enums",
        r#"
enum Color {
  Red
  Green
  Blue
}
enum Maybe {
  Missing
  Found(value: Int)
}

fn num(c: Color) -> Int {
  c match {
    Red -> 1
    Green -> 2
    Blue -> 3
  }
}
fn get(o: Maybe) -> Int {
  o match {
    Missing -> 0
    Found(value:) -> value
  }
}
fn main() {
  dbg(num(Blue))
  dbg(get(Found(value: 42)))
  dbg(get(Missing))
}
"#,
    ),
    (
        "lists",
        r#"
fn sum(xs: List[Int], acc: Int) -> Int {
  xs match {
    [] -> acc
    [x, ..rest] -> sum(rest, acc + x)
  }
}
fn main() {
  dbg(sum([1, 2, 3, 4], 0))
  dbg(sum([], 7))
}
"#,
    ),
    (
        "closures",
        r#"
fn adder(a: Int) -> fn(Int) -> Int {
  |b: Int| a + b
}
fn main() {
  add2 = adder(2)
  dbg(add2(40))
}
"#,
    ),
    (
        "strings",
        r#"
fn main() {
  dbg("x=#{1 + 2}!")
  dbg(String.append("ab", "cd"))
  dbg("ab" == "ab")
}
"#,
    ),
    (
        "strings_extended",
        "fn main() {\n  dbg(String.contains(\"hello world\", \"o w\"))\n  dbg(String.starts_with(\"hello\", \"he\"))\n  dbg(String.ends_with(\"hello\", \"lo\"))\n  dbg(String.split(\"a,b,c\", \",\"))\n  dbg(String.join([\"a\", \"b\", \"c\"], \"-\"))\n  dbg(String.trim(\"  hi  \"))\n  dbg(String.code_points(\"A\u{20AC}\"))\n  dbg(String.split(\"\", \",\"))\n  dbg(String.trim(\"\u{00A0}hi\u{2003}\"))\n  dbg(String.starts_with(\"h\u{00E9}llo\", \"h\u{00E9}\"))\n}\n",
    ),
    (
        "string_graphemes",
        r#"
fn main() {
  dbg(String.length("\u{0915}\u{094d}\u{0937}"))
  dbg(String.chars("\u{1f44d}\u{1f3fd}e\u{301}"))
  dbg(String.split("\u{1f1ef}\u{1f1f5}\u{1f1fa}\u{1f1f8}", ""))
  dbg(String.length("\r\n"))
  dbg(String.split("a\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}b", ""))
  dbg(String.join(String.split("x\u{1f1ef}\u{1f1f5}y", ""), "|"))
  dbg(String.length("\u{1100}\u{1161}\u{11a8}"))
  dbg(String.split("\u{ac00}\u{ac01}", ""))
}
"#,
    ),
    (
        "effects",
        r#"
effect Greet {
  fn hello(name: String) -> String
}

handler Hi: Greet {
  fn hello(name) { "hi #{name}" }
}

fn greet(name: String) -> String uses { Greet } {
  (use Greet).hello(name)
}

fn main() {
  with Hi {
    dbg(greet("bob"))
  }
}
"#,
    ),
    (
        "errors",
        r#"
error NotFound(id: Int)

fn risky(n: Int) -> Int fails NotFound {
  if n == 0 { fail NotFound(id: 0) }
  n
}

fn main() {
  a = risky(5) escape { NotFound(_) -> -1 }
  b = risky(0) escape { NotFound(_) -> -1 }
  dbg(a)
  dbg(b)
}
"#,
    ),
    (
        "escape_wildcard",
        r#"
error NotFound(id: Int)
error Empty
error Converted

fn find(id: Int) -> Int fails NotFound | Empty {
  if id == 0 { fail Empty }
  if id > 2 { fail NotFound(id:) }
  id
}

fn describe(id: Int) -> Int {
  find(id) escape {
    NotFound(id:) where id > 5 -> 100 + id
    NotFound(id: 3) -> 30
    _ -> -1
  }
}

fn or_else[A, E](f: fn() -> A fails E, default: A) -> A {
  f() escape { _ -> default }
}

fn convert(id: Int) -> Int fails Converted {
  find(id) escape { _ -> fail Converted }
}

fn main() {
  dbg(List.map([1, 3, 4, 9, 0], describe))
  dbg(or_else(|| find(2), -2))
  dbg(or_else(|| find(0), -2))
  dbg(convert(0) escape { Converted -> -3 })
}
"#,
    ),
    (
        "error_without_show",
        r#"
error Nope
error Retry(after: fn() -> Int)

fn retry(n: Int) -> Int fails Retry {
  if n > 0 { fail Retry(after: || n) }
  n
}

fn main() {
  dbg(retry(0))
  dbg(retry(1) escape { Retry(_) -> -1 })
  fail Nope
}
"#,
    ),
    (
        "state",
        r#"
import Std.State.{State}

fn bump(lines: List[String]) -> List[String] {
  List.append(lines, ["x"])
}

fn main() {
  (_, final) = State.run([], || {
    st = use State[List[String]]
    st.update(bump)
    st.update(bump)
  })
  dbg(final)
}
"#,
    ),
    (
        "effect_labels",
        r##"
import Std.State.{State}

effect Log {
  fn log(msg: String) -> ()
}

effect Audit of Log
effect Debug of Log default
effect AuditA of Log
effect AuditB of Log

handler PrintLog: Log {
  fn log(msg) { _ = dbg("print: #{msg}") }
}

handler AuditLog: Log {
  fn log(msg) { _ = dbg("audit: #{msg}") }
}

handler Tagged(tag: String): Log {
  init {
    _ = dbg("open")
    Self(tag: "t")
  }
  release {
    _ = dbg("close #{self.tag}")
  }
  fn log(msg) { _ = dbg("#{self.tag}: #{msg}") }
}

fn a() { (use Log).log("from a") }
fn b() { (use Log).log("from b") }

fn c() {
  with Audit { a() }
  with Debug { b() }
}

fn d() {
  with Audit { a() }
}

fn f() {
  with Audit by AuditA { c() }
  with Audit by AuditB { d() }
}

fn direct() {
  log = use Audit
  _ = List.map(["x", "y"], log.log)
  (use Debug).log("direct debug")
}

effect Hits of State[Int]
effect Misses of State[Int]

fn count(hit: Bool) {
  if hit { (use Hits).update(|n| n + 1) } else { (use Misses).update(|n| n + 1) }
}

fn tally() -> (Int, Int) uses { Hits, Misses } {
  count(True)
  count(False)
  count(True)
  ((use Hits).get(), (use Misses).get())
}

fn main() {
  with PrintLog, Audit by AuditLog { c() }
  with PrintLog, Audit by Log, Debug by Tagged() { c() }
  with PrintLog, AuditA by AuditLog, AuditB by Log { f() }
  with PrintLog, Audit by AuditLog { direct() }
  with PrintLog, Audit by AuditLog {
    with Tagged() { c() }
  }
  (_, misses) = State.run(0, || {
    with Misses by State[Int] {
      (counts, hits) = State.run(0, || with Hits by State[Int] { tally() })
      (h, m) = counts
      _ = dbg("tally #{h} #{m}, hits #{hits}")
    }
  })
  _ = dbg("misses #{misses}")
}
"##,
    ),
    // `[effect.handler]`, `[effect.with]`, `[effect.use]`, `[effect.label]`: a handler of
    // several effects runs its init and release once, shares `self`, is replaced effect by effect,
    // and its capability is passed as fewer effects.
    (
        "multi_effect_handler",
        r##"
effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

effect Audit {
  fn note(msg: String) -> ()
}

effect Replica of Query

handler Tx(conn: Int): Query + Execute {
  init(conn: Int) {
    _ = dbg("open #{conn}")
    Self(conn:)
  }
  release {
    _ = dbg("close #{self.conn}")
  }
  fn query(sql) {
    _ = dbg("query #{self.conn} #{sql}")
    self.conn
  }
  fn execute(sql) {
    _ = dbg("execute #{self.conn} #{sql}")
  }
}

handler Everything: Audit + Query + Execute {
  fn query(sql) { 7 }
  fn execute(sql) { _ = dbg("everything execute #{sql}") }
  fn note(msg) { _ = dbg("note #{msg}") }
}

handler FixedQuery: Query {
  fn query(sql) { 42 }
}

handler Logged: Query + Audit {
  fn query(sql) {
    (use Audit).note("logged #{sql}")
    1
  }
  fn note(msg) { _ = dbg("own note #{msg}") }
}

layer App {
  Tx(conn: 9)
}

fn read_only(q: use Query) -> Int { q.query("read only") }

fn read_write(rw: use Execute + Query) -> Int {
  rw.execute("write")
  read_only(rw) + rw.query("read")
}

fn audited(c: use Query + Audit + Execute) -> Int {
  c.note("audited")
  List.each(["a", "b"], c.note)
  read_write(c) + read_only(c)
}

fn both() -> Int uses { Query, Execute } {
  (use Execute).execute("by name")
  (use Query).query("by name")
}

fn main() {
  _ = dbg(with Tx(conn: 1) { both() })
  _ = dbg(with tx = Tx(conn: 2) { read_write(tx) })
  _ = dbg(with e = Everything { audited(e) })
  _ = dbg(with Tx(conn: 3), FixedQuery { both() })
  _ = dbg(with App() { both() })
  _ = dbg(with Replica by Tx(conn: 4) { (use Replica).query("replica") })
  with Everything {
    _ = dbg(with Logged { (use Query).query("x") })
  }
}
"##,
    ),
    // `[effect.decl]`, `[effect.handler]`: a handler member of several effects opens one handler
    // whose capability has all of them.
    (
        "multi_effect_handler_member",
        r##"
effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

effect Files {
  handler Lock(path: String): Query + Execute
}

handler MemFiles: Files {
  handler Lock(path: String): Query + Execute {
    init(path: String) {
      _ = dbg("lock #{path}")
      Self(path:)
    }
    release { _ = dbg("unlock #{self.path}") }
    fn query(sql) { 1 }
    fn execute(sql) { _ = dbg("execute #{self.path} #{sql}") }
  }
}

fn read_only(q: use Query) -> Int { q.query("a") }

fn main() {
  with MemFiles, l = Files.Lock("a") {
    l.execute("b")
    _ = dbg(read_only(l))
  }
}
"##,
    ),
    // `[effect.handler]`: `Self(...)` constructs the handler value in its init.
    (
        "handler_self",
        r##"
effect Log {
  fn log(msg: String) -> ()
}

effect Count {
  fn next() -> Int
}

handler Tagged(tag: String): Log {
  init(tag: String) {
    _ = dbg("open #{tag}")
    Self(tag:)
  }

  release {
    _ = dbg("close #{self.tag}")
  }

  fn log(msg) {
    _ = dbg("#{self.tag}: #{msg}")
  }
}

handler Counter(start: Int): Count {
  init {
    make = |n| Self(start: n * 10)
    make(4)
  }

  fn next() { self.start + 1 }
}

handler Quiet: Log {
  init { Self }
  fn log(msg) {
    _ = dbg("quiet: #{msg}")
  }
}

handler Plain(): Log {
  init { Self() }
  fn log(msg) {
    _ = dbg("plain: #{msg}")
  }
}

fn main() {
  with Tagged(tag: "a"), Counter() {
    (use Log).log("next #{(use Count).next()}")
  }
  with Quiet() {
    (use Log).log("hi")
  }
  with Plain() {
    (use Log).log("hi")
  }
}
"##,
    ),
    (
        "handler_init_args",
        r##"
effect Log {
  fn log(msg: String) -> ()
}

effect Count {
  fn next() -> Int
}

effect Audit of Log

error Bad

handler Tagged(tag: String): Log {
  init(tag: String, times: Int) {
    _ = dbg("open #{tag} #{times}")
    Self(tag:)
  }
  release {
    _ = dbg("close #{self.tag}")
  }
  fn log(msg) { _ = dbg("#{self.tag}: #{msg}") }
}

handler Counter(start: Int): Count {
  init(start: Int) {
    (use Log).log("counter from #{start}")
    Self(start:)
  }
  fn next() { self.start + 1 }
}

handler Quiet: Log {
  fn log(msg) { () }
}

fn note(s: String) -> String {
  _ = dbg("arg #{s}")
  s
}

fn number(s: String, n: Int) -> Int {
  _ = dbg("arg #{s}")
  n
}

fn bad(s: String) -> Int fails Bad {
  _ = dbg("arg #{s} fails")
  fail Bad
}

fn base() -> Int { 40 }

fn say(s: String) { _ = dbg(s) }

layer AppLive {
  Tagged(tag: "app", times: base() + 1)
  Counter(start: base())
}

fn main() {
  with Counter(start: number("one", 3)), Tagged(times: 2, tag: note("two")) {
    (use Log).log("next #{(use Count).next()}")
  }
  with AppLive() {
    (use Log).log("next #{(use Count).next()}")
  }
  with AppLive(), Tagged(tag: note("local"), times: 3) {
    (use Log).log("next #{(use Count).next()}")
  }
  with Tagged(tag: note("skipped"), times: 4), Quiet {
    (use Log).log("quiet")
  }
  with Audit by Tagged(tag: "audit", times: 5) {
    (use Audit).log("audited")
  }
  with Tagged(tag: note("first"), times: 6), Counter(start: bad("second")) {
    (use Log).log("unreachable")
  } escape {
    Bad -> say("failed with Bad")
  }
}
"##,
    ),
    // `[effect.with]`: the item list in parentheses has the meaning of the list without them.
    (
        "with_parenthesized_items",
        r##"
effect Log {
  fn log(msg: String) -> ()
}

effect Count {
  fn next() -> Int
}

handler Tagged(tag: String): Log {
  init(tag: String) {
    say("open #{tag}")
    Self(tag:)
  }

  release {
    say("close #{self.tag}")
  }

  fn log(msg) { say("#{self.tag}: #{msg}") }
}

handler Counter(start: Int): Count {
  init(start: Int) {
    log <- Log
    log.log("counter from #{start}")
    Self(start:)
  }

  release {
    say("close counter")
  }

  fn next() { self.start + 1 }
}

fn say(s: String) { _ = dbg(s) }

fn note(s: String) -> String {
  say("arg #{s}")
  s
}

fn report() uses { Log, Count } {
  log <- Log
  count <- Count
  log.log("next #{count.next()}")
}

fn number(s: String, n: Int) -> Int {
  say("arg #{s}")
  n
}

# The item list in parentheses has the meaning of the list without them (`[effect.with]`): the
# arguments are evaluated in the order the items are written, before any init runs; the inits
# run in the order of the requirements and the releases in the reverse order (`[dyn.with]`); a
# later item overrides an earlier one, whose arguments are not evaluated; and a named item
# provides nothing by name.
fn main() {
  with (
    Counter(start: number("one", 3)),
    Tagged(tag: note("skipped")),
    Tagged(tag: note("two")),
  ) {
    report()
  }
  # The same items without parentheses, with a trailing comma.
  with Counter(start: number("one", 3)), Tagged(tag: note("skipped")), Tagged(tag: note("two")), {
    report()
  }
  with (Tagged(tag: "outer")) {
    with (
      named = Tagged(tag: note("named")),
      Counter(start: number("three", 7))
    ) {
      named.log("by the name")
      report()
    }
  }
}
"##,
    ),
    (
        "constants",
        r#"
const NAMES = ["a", "b", "c"]
const GREETING = "hello #{List.length(NAMES)}"
const LIMIT = 3 * 7
const NEXT = LIMIT + 1

fn main() {
  dbg(GREETING)
  dbg(NAMES)
  dbg(NEXT)
  dbg(GREETING)
}
"#,
    ),
    (
        "const_defect",
        r#"
const OUTER = INNER + 1
const INNER = 1 / zero()

fn zero() -> Int { 0 }

fn main() {
  dbg(OUTER)
}
"#,
    ),
    (
        "const_self_reference",
        "const A: Int = if True { A } else { 0 }\nfn main() { dbg(A) }\n",
    ),
    (
        // The self-reference defect loses no name when a release adds a note while it unwinds.
        "const_self_reference_release",
        r#"
effect Pool {
  fn get() -> Int
}

handler PoolH: Pool {
  init { Self }
  release { panic("release failed") }
  fn get() { 0 }
}

const SELF: Int = with PoolH() { if True { SELF } else { 0 } }

fn main() {
  dbg(SELF)
}
"#,
    ),
    (
        "release_notes",
        r#"
effect Pool {
  fn get() -> Int
}

handler ResA: Pool {
  init { Self }
  release { panic("a failed") }
  fn get() { 0 }
}

handler ResB: Pool {
  init { Self }
  release { panic("b failed") }
  fn get() { 1 }
}

fn main() {
  with ResA() {
    with ResB() {
      panic("body")
    }
  }
}
"#,
    ),
    (
        // A failed assert that reaches main shows no location (`[cmd.test.outcome]`), also when
        // a release adds a note or a const remembers the defect.
        "assert_in_main",
        r#"
effect Pool {
  fn get() -> Int
}

handler Leaky: Pool {
  init { Self }
  release { panic("release failed") }
  fn get() { 1 }
}

const LIMIT: Int = limit()

fn limit() -> Int {
  assert 1 > 2
  3
}

fn main() {
  dbg(1)
  with Leaky() {
    if (use Pool).get() == 1 { assert LIMIT == 3 }
  }
}
"#,
    ),
    (
        "options",
        "fn main() {\n  dbg(Int.checked_add(1, 2))\n  dbg(Int.checked_add(2147483647, 1))\n  dbg(Int.checked_add(-2147483647, -2))\n  dbg(String.from_code_point(65))\n  dbg(String.from_code_point(8364))\n  dbg(String.from_code_point(55296))\n  dbg(Int.parse(\"42\"))\n}\n",
    ),
    (
        "escapes",
        r#"
fn main() {
  dbg("a\"b\\c")
  dbg("line1\nline2")
}
"#,
    ),
    (
        // Raw control characters (Rust escapes put the real bytes in the source) and `#{`.
        "controls",
        "fn main() {\n  dbg(\"tab:\there\")\n  dbg(\"one:\u{1}del:\u{7f}\")\n  dbg(\"hash:\\#{x}\")\n}\n",
    ),
    (
        "nested_and_empty",
        r#"
fn main() {
  dbg(String.code_points(""))
  dbg([[1, 2], [3]])
  dbg(["a", "b"])
  dbg(String.join(["only"], "-"))
  dbg("")
}
"#,
    ),
    (
        "multi_byte_split",
        r#"
fn main() {
  dbg(String.split("a\u{20AC}b\u{20AC}c", "\u{20AC}"))
  dbg(String.split("\u{20AC}", "\u{20AC}"))
}
"#,
    ),
    (
        "inspect",
        r##"
enum Shape {
  Square(side: Int)
  Rect(Int, Int)
  Empty
}
  derive Show

type Name(value: String)

impl Name: Show {
  fn show(self) { "<#{self.value}>" }
}

type Button(label: Name, on_click: fn(Int) -> Int)

fn twice(x: Int) -> Int { x * 2 }

fn show_any[A: Show](x: A) -> String { inspect(x) }

fn dbg_any[A](x: A) -> A { dbg(x) }

fn main() {
  dbg(inspect(42))
  dbg(inspect("a\"b\\c\nd \#{e}"))
  dbg(inspect([Square(side: 1), Rect(1, 2), Empty]))
  dbg(inspect((1, "a", [Some("x"), None])))
  dbg(show_any([Some(Name(value: "n"))]))
  dbg(twice)
  dbg(Button(label: Name(value: "dbg"), on_click: twice))
  dbg_any([(1, |x: Int| x + 1)])
  dbg_any([Button(label: Name(value: "g"), on_click: twice)])
  dbg("top")
}
"##,
    ),
    (
        "traits",
        r##"
type Point(x: Int, y: Int)
type Box[A](value: A)

trait Size {
  fn size(self) -> Int

  fn double(self) -> Int { Size.size(self) * 2 }
}

impl Point: Size {
  fn size(self) { self.x + self.y }
}

impl Box[A: Size]: Size {
  fn size(self) { Size.size(self.value) + 1 }

  fn double(self) { 0 }
}

fn total[A: Size](xs: List[A]) -> Int { List.fold(xs, 0, |acc, x| acc + Size.size(x)) }

fn main() {
  p = Point(x: 1, y: 2)
  dbg(Size.size(p))
  dbg(Size.double(p))
  dbg(Size.size(Box(value: Box(value: p))))
  dbg(Size.double(Box(value: p)))
  dbg(total([p, Point(x: 3, y: 4)]))
}
"##,
    ),
    (
        "error_with_a_function_field",
        r#"
error Retry(after: fn() -> Int)

fn attempt(n: Int) -> Int fails Retry {
  if n > 1 { fail Retry(after: || n) }
  n
}

fn main() {
  dbg(attempt(1))
  dbg(attempt(2))
}
"#,
    ),
    // The remainder does not round, whatever the exponents of the operands are.
    (
        "float_remainder",
        include_str!("../../emela-codegen-c/tests/programs/float_remainder.emel"),
    ),
    (
        "float_loops",
        include_str!("../../emela-codegen-c/tests/programs/float_loops.emel"),
    ),
    (
        "floats",
        r#"
fn parse(s: String) -> String {
  Float.to_string(Float.parse(s)) escape { ParseError(input:) -> "bad #{input}" }
}

fn main() {
  dbg(1.5)
  dbg(1.0)
  dbg(-0.0)
  dbg(0.1)
  dbg(0.1 + 0.2)
  dbg(1.0 / 3.0)
  dbg(1.0e21)
  dbg(1.0e20)
  dbg(1.5e-7)
  dbg(0.000001)
  dbg(123456789.125)
  dbg(1.7976931348623157e308)
  dbg(5.0e-324)
  dbg(2.0 / 0.0)
  dbg(-2.0 / 0.0)
  dbg(0.0 / 0.0)
  dbg(5.5 % 2.0)
  dbg(-5.5 % 2.0)
  dbg(Float.floor(-1.5))
  dbg(Float.ceil(-1.5))
  dbg(Float.round(2.5))
  dbg(Float.round(-2.5))
  dbg(Float.truncate(-2.7))
  dbg(Float.floor(2147483647.9))
  dbg(Float.truncate(-2147483648.9))
  dbg(Float.from_int(-2147483647 - 1))
  dbg(1.0 < 2.0)
  dbg(2.0 <= 1.0)
  dbg(0.0 / 0.0 == 0.0 / 0.0)
  dbg(parse("1.25"))
  dbg(parse("1e3"))
  dbg(parse("-0.0"))
  dbg(parse("Infinity"))
  dbg(parse("-Infinity"))
  dbg(parse("NaN"))
  dbg(parse("2.2250738585072011e-308"))
  dbg(parse("1."))
  dbg(parse(" 1"))
  dbg(5.641232424577593e-278)
  dbg(5.641232424577592e-278)
  dbg(3.6893488147419103e+19)
  dbg(3.68934881474191e+19)
  dbg(4.3039187809582457e-283)
  dbg(4.303918780958246e-283)
  dbg(Float.parse(Float.to_string(5.641232424577593e-278)) == 5.641232424577593e-278)
  dbg(Float.parse(Float.to_string(5.641232424577592e-278)) == 5.641232424577592e-278)
  dbg(Float.parse(Float.to_string(3.6893488147419103e+19)) == 3.6893488147419103e+19)
  dbg(Float.parse(Float.to_string(3.68934881474191e+19)) == 3.68934881474191e+19)
  dbg(Float.parse(Float.to_string(4.3039187809582457e-283)) == 4.3039187809582457e-283)
  dbg(Float.parse(Float.to_string(4.303918780958246e-283)) == 4.303918780958246e-283)
}
"#,
    ),
    (
        "float_defect",
        "fn main() {\n  dbg(Float.floor(0.0 / 0.0))\n}\n",
    ),
    (
        "derived",
        r##"
type Name(value: String)

impl Name: Show {
  fn show(self) { "<#{self.value}>" }
}

type User(id: Int, name: Name, nick: String) derive Show

enum Tree[A] {
  Leaf
  Node(Tree[A], A, Tree[A])
}
  derive Eq, Ord, Show

fn main() {
  dbg(Show.show(User(id: 1, name: Name(value: "ann"), nick: "a\"n")))
  t = Node(Leaf, 2, Node(Leaf, 3, Leaf))
  dbg(Show.show(t))
  dbg(Eq.eq(t, t))
  dbg(Ord.compare(t, Node(Leaf, 2, Leaf)))
  dbg(Ord.compare(Leaf, t))
}
"##,
    ),
    // `[fn.operator]`, `[api.uint8]`, `[api.uint]`, `[api.uint64]`: shared with the C programs,
    // so the three targets compute the same unsigned values.
    (
        "unsigned",
        include_str!("../../emela-codegen-c/tests/programs/unsigned.emel"),
    ),
    (
        "unsigned_div_zero",
        include_str!("../../emela-codegen-c/tests/programs/unsigned_div_zero.emel"),
    ),
    (
        "unsigned64_rem_zero",
        include_str!("../../emela-codegen-c/tests/programs/unsigned64_rem_zero.emel"),
    ),
    (
        "unsigned_shift_negative",
        include_str!("../../emela-codegen-c/tests/programs/unsigned_shift_negative.emel"),
    ),
    (
        "http_values",
        // Shared with the C programs, so the three targets run the same requests and responses.
        include_str!("../../emela-codegen-c/tests/programs/http_values.emel"),
    ),
    (
        "variant_qualified",
        // Shared with the C programs: variants with the same name in two enums, qualified by
        // their enum (`[data.enum]`), are distinct constructors on the three targets.
        include_str!("../../emela-codegen-c/tests/programs/variant_qualified.emel"),
    ),
    (
        "method_calls",
        // Shared with the C programs: method calls run the same on the three targets.
        include_str!("../../emela-codegen-c/tests/programs/method_calls.emel"),
    ),
    (
        "deep_recursion",
        "fn count(n: Int, acc: Int) -> Int {\n  if n == 0 { acc } else { count(n - 1, acc + 1) }\n}\nfn main() {\n  dbg(count(100000, 0))\n}\n",
    ),
    (
        "attempt",
        r#"
import Std.Exit.{Exit, Success, Failure}
import Std.Cause.{Cause}

error Boom

error NotFound(id: Int) derive Show

fn boom() -> Int fails Boom { fail Boom }

fn cause[A, E](e: Exit[A, E]) {
  e match {
    Success(_) -> dbg("success")
    Failure(c) -> {
      dbg(Cause.kind(c))
      dbg(Cause.to_string(c))
    }
  }
}

fn main() {
  dbg(Exit.attempt(|| 40 + 2))
  dbg(Exit.attempt(|| "text"))
  dbg(Exit.attempt(|| 0.5))
  dbg(Exit.attempt(|| ()))
  dbg(Exit.attempt(|| boom()))
  cause(Exit.attempt(|| boom()))
  cause(Exit.attempt(|| fail NotFound(id: 7)))
  cause(Exit.attempt(|| panic("bad")))
  dbg(Exit.attempt(|| boom()) match {
    Success(v) -> v
    Failure(c) -> Cause.raise(c)
  } escape { Boom -> -1 })
  cause(Exit.attempt(|| {
    Exit.attempt(|| panic("again")) match {
      Success(v) -> v
      Failure(c) -> Cause.raise(c)
    }
  }))
}
"#,
    ),
    // `[api.std.bytes]`: the same program as the JS and C parity test.
    (
        "bytes",
        include_str!("../../emela-codegen-c/tests/programs/bytes.emel"),
    ),
    (
        "bytes_get",
        include_str!("../../emela-codegen-c/tests/programs/bytes_get.emel"),
    ),
    (
        "bytes_hex_defect",
        include_str!("../../emela-codegen-c/tests/programs/bytes_hex_defect.emel"),
    ),
    // `[grammar.expr]`, `[fn.match]`: guards after `where`, and after `if` (W1401).
    (
        "match_guard",
        include_str!("../../emela-codegen-c/tests/programs/match_guard.emel"),
    ),
    // `[effect.with]`, `[effect.label]`: items that open a handler member without a name and on
    // the right of `by`, the same program as the JS and C parity tests.
    (
        "member_items_without_a_name",
        include_str!("../../emela-codegen-c/tests/programs/member_items_without_a_name.emel"),
    ),
    // `[effect.layer]`, `[dyn.with]`: parameterized layers, nested layers, partial/full
    // overriding, and handler member items (`E.M(...)`, `c.M(...)`).
    (
        "layer_parameters",
        include_str!("../../emela-codegen-c/tests/programs/layer_parameters.emel"),
    ),
    // `[api.std.array]`: the same programs as the JS and C parity tests.
    (
        "array",
        include_str!("../../emela-codegen-c/tests/programs/array.emel"),
    ),
    (
        "array_repeat",
        include_str!("../../emela-codegen-c/tests/programs/array_repeat.emel"),
    ),
    (
        "array_set_defect",
        include_str!("../../emela-codegen-c/tests/programs/array_set_defect.emel"),
    ),
    (
        "array_set_negative",
        include_str!("../../emela-codegen-c/tests/programs/array_set_negative.emel"),
    ),
    // A value that holds a NaN is not equal to itself (`[trait.builtin]`).
    (
        "structural_nan",
        include_str!("../../emela-codegen-c/tests/programs/structural_nan.emel"),
    ),
    // `[lib.api-rules]`: `each`, and the order in which the standard library calls `f`.
    (
        "each",
        include_str!("../../emela-codegen-c/tests/programs/each.emel"),
    ),
    // `[lib.api-rules]`: `any` and `all` of Map and Set, in key order, until the result is decided.
    (
        "any_all",
        include_str!("../../emela-codegen-c/tests/programs/any_all.emel"),
    ),
    (
        "call_order",
        include_str!("../../emela-codegen-c/tests/programs/call_order.emel"),
    ),
    // `[api.list]`: the costs of List, and no deeper stack for a longer list.
    (
        "list_costs",
        include_str!("../../emela-codegen-c/tests/programs/list_costs.emel"),
    ),
    // `[task.semaphore]` and `[task.queue]`: the lines of waiting tasks, interruption while
    // waiting, and the end of the group.
    (
        "task_semaphore",
        include_str!("../../emela-codegen-c/tests/programs/task_semaphore.emel"),
    ),
    (
        "task_queue",
        include_str!("../../emela-codegen-c/tests/programs/task_queue.emel"),
    ),
    // `[task.queue]`, `[task.semaphore]`: the built-in handlers as items of a
    // with, Permits and TryPermits, their defects, and dbg of the capabilities.
    (
        "builtin_handlers",
        include_str!("../../emela-codegen-c/tests/programs/builtin_handlers.emel"),
    ),
    // `[task.background]`: the release waits without interrupting, on_failure, a defect in it, and
    // an interruption from outside passed on to the tasks.
    (
        "task_background",
        include_str!("../../emela-codegen-c/tests/programs/task_background.emel"),
    ),
    // `[task.background]`: a background does not close. Tasks open backgrounds of their own after
    // the body has ended, the body starts tasks after a task failed, `on_failure` starts a task, and a
    // task started after the with was interrupted from outside is interrupted before it starts
    // running.
    (
        "task_background_open",
        include_str!("../../emela-codegen-c/tests/programs/task_background_open.emel"),
    ),
    // Records and tuples of numbers as the results of task functions that nothing joins.
    (
        "task_value_result",
        include_str!("../../emela-codegen-c/tests/programs/task_value_result.emel"),
    ),
    // `[trait.derive]`: derived Encode, Decode, ObjectKey and Shaped, with `@key` and `@tag`.
    (
        "derive_encode_decode",
        include_str!("../../emela-codegen-c/tests/programs/derive_encode_decode.emel"),
    ),
    // `[trait.derive]`, `[api.std.dynamic.presence]`: a missing key and null in derived Encode
    // and Decode.
    (
        "field_presence",
        include_str!("../../emela-codegen-c/tests/programs/field_presence.emel"),
    ),
    (
        "local_fns",
        r#"
error Boom(at: Int)

fn range(from: Int, to: Int) -> List[Int] {
  fn onto(to: Int, acc: List[Int]) -> List[Int] {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
  onto(to, [])
}

fn first[A](xs: List[A], fallback: A) -> A {
  fn go(ys: List[A]) -> A {
    ys match {
      [y, ..] -> y
      [] -> fallback
    }
  }
  go(xs)
}

fn len(xs: List[Int]) -> Int {
  fn go(ys: List[Int]) -> Int {
    ys match {
      [] -> 0
      [_, ..rest] -> 1 + go(rest)
    }
  }
  go(xs)
}

fn check(n: Int) -> Int fails Boom {
  fn go(i: Int) -> Int fails Boom { if i == n { fail Boom(at: i) } else { i } }
  go(3)
}

fn main() {
  base = 10
  fn add(a: Int, b: Int) -> Int { base + a - b }
  f = add
  fn down(n: Int, acc: Int) -> Int { if n == 0 { acc } else { down(n - 1, acc + 1) } }
  dbg(range(1, 5))
  dbg(first([7, 8], 0))
  dbg(first([], "none"))
  dbg(len(range(0, 100)))
  dbg(add(b: 1, a: 5))
  dbg(f(2, 1))
  dbg(List.map([1, 2], |x| add(x, 0)))
  dbg(down(1000000, 0))
  dbg(check(3) escape { Boom(at:) -> 0 - at })
  dbg(check(4) escape { Boom(at:) -> 0 - at })
}
"#,
    ),
    // `[fn.loop]`: loop expressions, their initial values evaluated left to right outside the
    // loop, calls with positional and named arguments, a pipe into the name, a deep loop, errors
    // of the body, a handler provided by the `with` around it, and a nested loop.
    (
        "loop_exprs",
        r##"
error Boom(at: Int)

effect Name {
  fn name() -> String
}

handler Alice: Name {
  fn name() { "alice" }
}

type Point(x: Int, y: Int)

fn range(from: Int, to: Int) -> List[Int] {
  loop onto(to:, acc: []) {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
}

fn noisy(label: String, n: Int) -> Int {
  _ = dbg(label)
  n
}

fn order(a: Int) -> Int {
  loop go(a: noisy("a", 1), b: noisy("b", a)) { a * 10 + b }
}

fn named(n: Int) -> Int {
  loop go(i: n, acc: 0) {
    if i == 0 { acc } else { go(acc: acc + i, i: i - 1) }
  }
}

fn piped(n: Int) -> Int {
  loop go(i: n) {
    if i <= 0 { i } else { i - 1 |> go }
  }
}

fn walk(p: Point, steps: Int) -> Int {
  loop go(q: p, n: steps) {
    if n == 0 { q.x * 100 + q.y } else { go(Point(x: q.x + 1, y: q.y * 2), n - 1) }
  }
}

fn first_negative(xs: List[Int]) -> Int fails Boom {
  loop go(ys: xs, i: 0) {
    ys match {
      [] -> i
      [y, ..rest] -> if y < 0 { fail Boom(at: i) } else { go(rest, i + 1) }
    }
  }
}

fn greet(times: Int) -> String {
  with Alice {
    loop go(n: times, acc: "") {
      name <- Name
      if n == 0 { acc } else { go(n - 1, "#{acc}#{name.name()}") }
    }
  }
}

fn nested(n: Int) -> Int {
  loop outer(i: n, total: 0) {
    if i == 0 { total } else {
      row = loop inner(j: i, acc: 0) {
        if j == 0 { acc } else { inner(j - 1, acc + j) }
      }
      outer(i - 1, total + row)
    }
  }
}

fn main() {
  dbg(range(1, 5))
  dbg(order(7))
  dbg(loop go(n: 0) { if n == 1000000 { n } else { go(n + 1) } })
  dbg(named(4))
  dbg(piped(5))
  dbg(walk(Point(x: 0, y: 1), 3))
  dbg(first_negative([1, 2, 3]) escape { Boom(at:) -> 0 - at })
  dbg(first_negative([1, -2, 3]) escape { Boom(at:) -> 0 - at })
  dbg(greet(2))
  dbg(nested(4))
}
"##,
    ),
    // `[effect.with]`, `[effect.handler]`: handler members opened by `with` and inside an init,
    // released in reverse order, those opened by an init after the handler that opened them.
    (
        "handler_members",
        r#"
effect Counter {
  fn next() -> Int
}

effect Counters {
  handler Open(start: Int): Counter
}

handler Plain: Counters {
  handler Open(start: Int): Counter {
    init(start: Int) {
      dbg("open #{start}")
      Self(start:)
    }
    release { dbg("close #{self.start}") }
    fn next() { self.start + 1 }
  }
}

handler Doubled: Counters {
  handler Open(inner: use Counter): Counter {
    init(start: Int) { Self(inner: Counters.Open(start * 2)) }
    release { dbg("close doubled") }
    fn next() { self.inner.next() * 2 }
  }
}

fn twice(c: use Counter) -> Int { c.next() + c.next() }

fn main() {
  with Plain {
    with a = Counters.Open(1), b = Counters.Open(10) {
      dbg(twice(a) + twice(b))
    }
    with Doubled {
      with d = Counters.Open(3) { dbg(twice(d)) }
    }
  }
}
"#,
    ),
    // `[effect.state]`: the built-in handler State in a with, in a layer and on the right of `by`.
    (
        "state_handler",
        include_str!("../../emela-codegen-c/tests/programs/state_handler.emel"),
    ),
    // `[effect.handler]`, `[effect.with]`, `[effect.layer]`, `[effect.label]`: handlers with type
    // parameters, copied for the type arguments of each item.
    (
        "generic_handler",
        r#"
import Std.State.{State}

effect Cell[A] {
  fn read() -> A
}

handler Memory[A](initial: A): Cell[A] {
  init(initial: A) {
    dbg(initial)
    Self(initial:)
  }

  release {
    dbg(self.initial)
  }

  fn read() { self.initial }
}

handler Pass[S]: State[S] {
  fn get() {
    st <- State[S]
    st.get()
  }

  fn set(value) {
    st <- State[S]
    st.set(value)
  }

  fn update(f) {
    st <- State[S]
    st.update(f)
  }
}

effect Hits of State[Int]

fn ints() -> Int uses { Cell[Int] } {
  c <- Cell[Int]
  c.read() + 1
}

fn names() -> String uses { Cell[String] } {
  c <- Cell[String]
  c.read()
}

fn hits() -> Int uses { Hits } {
  h <- Hits
  h.update(|n| n + 10)
  h.get()
}

fn touch() { with x = Pass { x.set(x.get()) } }

layer Both {
  Memory(initial: 7)
  Memory[String](initial: "seven")
}

fn main() {
  with Memory(initial: 1) { dbg(ints()) }
  with c = Memory[List[Int]](initial: [2]) { dbg(c.read()) }
  with Both() { dbg((ints(), names())) }
  dbg(State.run(5, || with Hits by Pass { hits() }))
  dbg(State.run("touched", || touch()))
}
"#,
    ),
    // `[effect.handler]`: handler members of a handler with type parameters. Each copy of the
    // outer handler opens the copies of its inner handlers for the same type arguments, with and
    // without state and release.
    (
        "generic_handler_member",
        r##"
effect Cell[T] {
  fn get() -> T
}

effect Log[T] {
  fn put(x: T) -> ()
}

effect Store[T] {
  handler Open(v: T): Cell[T]
  handler Logger(): Log[T]
}

handler Mem[T]: Store[T] {
  handler Open(v: T): Cell[T] {
    init(v: T) {
      _ = dbg(v)
      Self(v:)
    }

    release { _ = dbg(self.v) }

    fn get() { self.v }
  }

  handler Logger(): Log[T] {
    fn put(x) { _ = dbg(x) }
  }
}

fn main() {
  with Mem[Int] {
    with c = Store.Open(1), l = Store.Logger() { l.put(c.get() + 1) }
  }
  with s = Mem[String] {
    with c = s.Open("a"), l = s.Logger() { l.put("#{c.get()}b") }
  }
}
"##,
    ),
    // Capability types with a type parameter in the fields of handlers and types (`[effect.use]`,
    // `[effect.handler]`).
    (
        "unused_generic_handler_capability_field",
        include_str!(
            "../../emela-codegen-c/tests/programs/unused_generic_handler_capability_field.emel"
        ),
    ),
    (
        "generic_handler_capability_field",
        include_str!("../../emela-codegen-c/tests/programs/generic_handler_capability_field.emel"),
    ),
    (
        "generic_handler_queue_field",
        include_str!("../../emela-codegen-c/tests/programs/generic_handler_queue_field.emel"),
    ),
    (
        "generic_handler_opens_member",
        include_str!("../../emela-codegen-c/tests/programs/generic_handler_opens_member.emel"),
    ),
    (
        "generic_type_capability_field",
        include_str!("../../emela-codegen-c/tests/programs/generic_type_capability_field.emel"),
    ),
    (
        "two_set_params",
        include_str!("../../emela-codegen-c/tests/programs/two_set_params.emel"),
    ),
    // The capability sets that a type hides (`[type.rules]`) are not type arguments at run time.
    (
        "hidden_capability_sets",
        include_str!("../../emela-codegen-c/tests/programs/hidden_capability_sets.emel"),
    ),
    // `[effect.handler]`: loops and local fns inside a handler with type parameters, in its init,
    // release, operations and inner handlers, and the functions of its bounds called in them.
    (
        "generic_handler_loop",
        include_str!("../../emela-codegen-c/tests/programs/generic_handler_loop.emel"),
    ),
    (
        "generic_handler_loop_bounds",
        include_str!("../../emela-codegen-c/tests/programs/generic_handler_loop_bounds.emel"),
    ),
    // Patterns as parameters of the fns of impls and handlers (`[fn.decl]`).
    // `fn name by e` in impls and handlers: when e is evaluated (#1080).
    (
        "delegation_by",
        include_str!("../../emela-codegen-c/tests/programs/delegation_by.emel"),
    ),
    // `fn name by e` in impls and handlers, with type parameters and suspending operations (#1080).
    (
        "delegation_by_generic",
        include_str!("../../emela-codegen-c/tests/programs/delegation_by_generic.emel"),
    ),
    (
        "impl_handler_param_patterns",
        include_str!("../../emela-codegen-c/tests/programs/impl_handler_param_patterns.emel"),
    ),
    // Records and tuples as arguments of `suspend fn` operations that are state machines (#1151).
    (
        "suspend_record_argument",
        include_str!("../../emela-codegen-c/tests/programs/suspend_record_argument.emel"),
    ),
    // Suspension points in arms that nothing reaches (#1182).
    (
        "suspend_unreachable",
        include_str!("../../emela-codegen-c/tests/programs/suspend_unreachable.emel"),
    ),
    // The capabilities in the fields of handlers are in R (`[type.rules]`).
    (
        "handler_field_capability",
        include_str!("../../emela-codegen-c/tests/programs/handler_field_capability.emel"),
    ),
    (
        "recursive_set_params",
        include_str!("../../emela-codegen-c/tests/programs/recursive_set_params.emel"),
    ),
    (
        "captured_capabilities",
        include_str!("../../emela-codegen-c/tests/programs/captured_capabilities.emel"),
    ),
    (
        "init_captures",
        include_str!("../../emela-codegen-c/tests/programs/init_captures.emel"),
    ),
    (
        "held_captures",
        include_str!("../../emela-codegen-c/tests/programs/held_captures.emel"),
    ),
    // A capability of several effects passed as fewer of them (`[effect.use]`).
    (
        "narrowed_capability_arguments",
        include_str!("../../emela-codegen-c/tests/programs/narrowed_capability_arguments.emel"),
    ),
    (
        "written_back_set_params",
        include_str!("../../emela-codegen-c/tests/programs/written_back_set_params.emel"),
    ),
    // A record and a tuple as results of a call through a function value that may suspend, where
    // no function with that result does.
    (
        "suspend_value_record_result",
        include_str!("../../emela-codegen-c/tests/programs/suspend_value_record_result.emel"),
    ),
    // An impl on a type with set type parameters (`[trait.impl]`, issue #1132).
    (
        "impl_set_params",
        include_str!("../../emela-codegen-c/tests/programs/impl_set_params.emel"),
    ),
];

/// Programs that build on JS but stop on WASM, with a part of the diagnostic message that stops
/// them. `[target.wasm.unsupported]` lists no construct, so the list is empty; it stays so a
/// future unsupported construct is added here with its diagnostic.
const NOT_ON_WASM: &[(&str, &str, &str)] = &[];

/// The Unicode version of the Node used for the JS target (`process.versions.unicode`).
fn node_unicode() -> Option<&'static str> {
    static VERSION: OnceLock<Option<String>> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            let output = Command::new(js_host_program())
                .arg("-e")
                .arg("process.stdout.write(process.versions.unicode)")
                .output()
                .ok()?;
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        })
        .as_deref()
}

fn out_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "emela-driver-wasm-parity-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Whether wasmtime starts; prints why the tests are skipped otherwise.
fn have_wasmtime() -> bool {
    let wasmtime = wasmtime_program();
    let ok = Command::new(&wasmtime)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: cannot start `{}`", wasmtime.display());
    }
    ok
}

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    code: i32,
    stdout: String,
    stderr: String,
}

/// Runs `src` on `target`: its exit code, stdout and stderr, or the diagnostics that stopped it.
fn run_on(name: &str, src: &str, target: Target) -> Result<Outcome, Box<Analysis>> {
    run_on_with_wasm_options(name, src, target, WasmOptions::default())
}

/// [`run_on`] with the WASM emitter's representation choices. The other targets ignore them.
fn run_on_with_wasm_options(
    name: &str,
    src: &str,
    target: Target,
    wasm_options: WasmOptions,
) -> Result<Outcome, Box<Analysis>> {
    // A program enables experimental features with lines `# experimental: <name>`
    // (`[intro.experimental]`).
    let manifest: String = src
        .lines()
        .filter_map(|line| line.strip_prefix("# experimental: "))
        .fold(String::new(), |mut out, name| {
            if out.is_empty() {
                out.push_str("[experimental]\n");
            }
            out.push_str(&format!("{} = true\n", name.trim()));
            out
        });
    let fs = MemoryFiles::new([
        ("app/Pome.toml", manifest.as_str()),
        ("app/src/main.emel", src),
    ]);
    let input = Input::resolve(&fs, Path::new("app")).unwrap();
    let options = RunOptions {
        out_dir: out_dir(&format!("{name}-{target}")),
        js_host: match target {
            Target::Wasm => wasmtime_program(),
            _ => js_host_program(),
        },
        args: Vec::new(),
        output: Output::Capture,
    };
    let mut frontend = Lower::default().with_target(target);
    let (analysis, output) = match target {
        Target::Js => run(&fs, &input, &mut frontend, &mut CoreJs, &options, |_, _| {}),
        Target::Wasm => run(
            &fs,
            &input,
            &mut frontend,
            &mut CoreWasm::default().with_wasm_options(wasm_options),
            &options,
            |_, _| {},
        ),
        Target::Native => unreachable!("parity compares js and wasm"),
    };
    let _ = std::fs::remove_dir_all(&options.out_dir);
    match output {
        Some(out) if !analysis.has_errors() => Ok(Outcome {
            code: out.code,
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }),
        _ => Err(Box::new(analysis)),
    }
}

fn messages(analysis: &Analysis) -> Vec<String> {
    analysis
        .diagnostics
        .iter()
        .map(|d| format!("{:?} {}", d.code, d.message))
        .collect()
}

/// The program `name` runs the same on JS and on WASM.
fn program_agrees_on_js_and_wasm(name: &str, src: &str) {
    if !have_wasmtime() {
        return;
    }
    if name == "string_graphemes" {
        match node_unicode() {
            Some(version) if version.starts_with("17.") => {}
            Some(version) => {
                eprintln!(
                    "skipping {name}: node uses Unicode {version}, need 17.x \
                     (Node 24.18 / ICU 78.3)"
                );
                return;
            }
            // Let the normal JS build report a missing node.
            None => {}
        }
    }
    let js = run_on(name, src, Target::Js).unwrap_or_else(|analysis| {
        panic!(
            "{name}: JS did not build:\n{}",
            messages(&analysis).join("\n")
        )
    });
    let wasm = run_on(name, src, Target::Wasm).unwrap_or_else(|analysis| {
        panic!(
            "{name}: WASM did not build:\n{}",
            messages(&analysis).join("\n")
        )
    });
    assert!(
        js == wasm,
        "{name}: JS and WASM differ\n  JS:   {js:?}\n  WASM: {wasm:?}"
    );
}

/// The default build holds eligible records and tuples by value (E1 step 6). Running the same
/// program with the explicitly boxed representation must give the same output, so the by-value
/// path is always compared against the representation it replaced.
#[test]
fn boxed_and_by_value_representations_agree_on_wasm() {
    if !have_wasmtime() {
        return;
    }
    // `traits` constructs, passes and reads `Point` and `Box`, all of whose fields are scalars, so
    // both representations reach the emitter.
    let (_, src) = PROGRAMS
        .iter()
        .find(|(name, _)| *name == "traits")
        .expect("the `traits` program");
    let boxed = run_on_with_wasm_options(
        "representation-boxed",
        src,
        Target::Wasm,
        WasmOptions::boxed(),
    )
    .unwrap_or_else(|analysis| panic!("boxed build failed:\n{}", messages(&analysis).join("\n")));
    let by_value = run_on_with_wasm_options(
        "representation-by-value",
        src,
        Target::Wasm,
        WasmOptions::default(),
    )
    .unwrap_or_else(|analysis| {
        panic!("by-value build failed:\n{}", messages(&analysis).join("\n"))
    });
    assert_eq!(
        boxed, by_value,
        "the boxed and by-value representations differ"
    );
    assert!(
        !by_value.stderr.is_empty(),
        "the program must print its values"
    );
}

/// Long decimal inputs whose kept prefix is exactly a rounding midpoint. They exercise the
/// sticky bit of `Float.parse`: a digit far past the prefix (`1e-1000` or `1e-400` away from the
/// midpoint) decides whether the result rounds up or down.
fn float_binade_boundaries_agree() {
    if !have_wasmtime() {
        return;
    }
    // The midpoint between `1.0` and the next value (`1 + 2^-53`) plus `1e-1000`; rounds up.
    let upper_midpoint_of_one = "1.00000000000000011102230246251565404236316680908203125";
    let long = format!("{upper_midpoint_of_one}{}1", "0".repeat(946));
    // The midpoint between `2.0` and the value below it (`2 - 2^-53`), where the spacing halves,
    // plus `1e-1000` (rounds up to `2.0`) and minus `1e-1000` (rounds down).
    let lower_midpoint_of_two = "1.99999999999999988897769753748434595763683319091796875";
    let below_two_plus = format!("{lower_midpoint_of_two}{}1", "0".repeat(946));
    let below_two_minus = format!(
        "{}4{}",
        &lower_midpoint_of_two[..lower_midpoint_of_two.len() - 1],
        "9".repeat(947)
    );
    // The midpoint between `2^-940` and the value below it, where the spacing halves, plus
    // `1e-400` (rounds up to `2^-940`) and minus `1e-400` (rounds down).
    const MID940_PLUS: &str = r"0.0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001075979695239561483777072477772896074635094516691117125448020546603240539387726582021595911969458952933221273331410415223859788488456668170033636639775606559493555975440516565180825997389970088147382452531623758360409886551424296132080794234440609781551703426704888919440901549501484952854207838836112069648714903885585980785165990775218294313779769805151898192120053077589252739633927572002277949120432807835019821447557965909832461958333493648264294970458816923955734617685882095528156293361305439246899064220934909907703441303124831591674683726509538299025575645771392094967790955333135406408333968888240519732039940574591070524969407112047698885885932798007197708548519921034625212996616028249263763427734375";
    let mid940_minus = MID940_PLUS.replacen("1410415223859788", "1410413223859788", 1);
    let src = format!(
        r#"
fn main() {{
  dbg(Float.to_string(Float.parse("{long}")))
  dbg(Float.to_string(Float.parse("{below_two_plus}")))
  dbg(Float.to_string(Float.parse("{below_two_minus}")))
  dbg(Float.to_string(Float.parse("{MID940_PLUS}")))
  dbg(Float.to_string(Float.parse("{mid940_minus}")))
  dbg(Float.parse(Float.to_string(5.641232424577593e-278)) == 5.641232424577593e-278)
  dbg(Float.parse(Float.to_string(3.6893488147419103e+19)) == 3.6893488147419103e+19)
}}
"#
    );
    let js = match run_on("float-boundaries", &src, Target::Js) {
        Ok(out) => out,
        Err(analysis) => panic!("JS did not build:\n{}", messages(&analysis).join("\n")),
    };
    let wasm = match run_on("float-boundaries", &src, Target::Wasm) {
        Ok(out) => out,
        Err(analysis) => panic!("WASM did not build:\n{}", messages(&analysis).join("\n")),
    };
    assert_eq!(js, wasm);
}

/// Inputs whose exponent has more than six digits and is offset by as many digits in the
/// significand. The exponent must not stop accumulating before it outgrows any digit count.
fn float_long_exponents_agree() {
    if !have_wasmtime() {
        return;
    }
    let zeros = "0".repeat(1_000_000);
    let src = format!(
        r#"
fn main() {{
  dbg(Float.to_string(Float.parse("1{zeros}e-1000000")))
  dbg(Float.to_string(Float.parse("0.{zeros}1e1000001")))
  dbg(Float.to_string(Float.parse("1e99999999999999999999")))
  dbg(Float.to_string(Float.parse("1e-99999999999999999999")))
}}
"#
    );
    let js = match run_on("float-long-exponents", &src, Target::Js) {
        Ok(out) => out,
        Err(analysis) => panic!("JS did not build:\n{}", messages(&analysis).join("\n")),
    };
    let wasm = match run_on("float-long-exponents", &src, Target::Wasm) {
        Ok(out) => out,
        Err(analysis) => panic!("WASM did not build:\n{}", messages(&analysis).join("\n")),
    };
    assert_eq!(js, wasm);
}

fn unsupported_programs_stop_on_wasm() {
    if !have_wasmtime() {
        return;
    }
    let mut failures = Vec::new();
    for (name, src, message) in NOT_ON_WASM {
        if let Err(analysis) = run_on(name, src, Target::Js) {
            failures.push(format!(
                "{name}: JS did not build:\n{}",
                messages(&analysis).join("\n")
            ));
        }
        match run_on(name, src, Target::Wasm) {
            Ok(out) => failures.push(format!("{name}: WASM ran but should not have: {out:?}")),
            Err(analysis) => {
                let messages = messages(&analysis);
                if !messages.iter().any(|m| m.contains(message)) {
                    failures.push(format!(
                        "{name}: the WASM diagnostic does not mention {message:?}:\n{}",
                        messages.join("\n")
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
