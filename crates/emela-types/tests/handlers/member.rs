//! Handler members (`[effect.decl]`, `[effect.handler]`, `[effect.with]`, `[effect.use]`,
//! `[type.rules]`, `[type.effect-bound]`).
//!
//! The output shows each fn's type and its local variables' types, then the diagnostics.

use crate::common;

use common::render_bodies;

const FILES: &str = r#"
effect ReadFile {
  fn read(max: Int) -> Int
}

error Missing

effect Files {
  handler Open(path: String): ReadFile fails Missing
}

effect Console {
  fn print_line(s: String) -> ()
}

handler MemFiles: Files {
  handler Open(path: String, n: Int): ReadFile {
    init(path: String) { Self(path:, n: 3) }
    fn read(max) { self.n + max }
  }
}
"#;

fn run(src: &str) -> String {
    render_bodies(&format!("{FILES}{src}"))
}

/// `x = Files.Open(p)` requires Files, fails as the member declares, and binds x to `use
/// ReadFile` (`[type.rules]`); the operations of x add x, which the `with` removes. Opening
/// through a capability requires the capability (`[effect.use]`).
#[test]
fn opening_handler_members() {
    insta::assert_snapshot!(run(r#"
fn count(f: use ReadFile) -> Int { f.read(1) }

fn by_effect(path: String) {
  with f = Files.Open(path), g = Files.Open("b") {
    count(f) + g.read(2)
  }
}

fn by_capability(fs: use Files, path: String) {
  with f = fs.Open(path) {
    count(f)
  }
}

fn in_lambda(path: String) {
  with f = Files.Open(path) {
    read = || f.read(1)
    read()
  }
}

fn provided_here() {
  with MemFiles, f = Files.Open("a") {
    count(f)
  } escape {
    Missing -> 0
  }
}
"#));
}

/// A bound item that is not a handler member provides nothing by name either
/// (`[effect.with]`): the body's use of Console by name is left to the caller.
#[test]
fn binding_handlers() {
    insta::assert_snapshot!(run(r#"
handler Out: Console {
  fn print_line(s) { () }
}

handler Err: Console {
  fn print_line(s) { () }
}

fn both() {
  with out = Out, err = Err {
    out.print_line("a")
    err.print_line("b")
    console <- Console
    console.print_line("c")
  }
}
"#));
}

/// An inner handler's requirements are the outer handler's; inside an init, a handler member is
/// opened by calling it, and one of the handler's own effect is the outer provider's. The
/// capability of one that the init opened is not a requirement through the field that holds it
/// (`[type.rules]`).
#[test]
fn wrapping_providers() {
    insta::assert_snapshot!(run(r#"
handler TracedFiles: Files {
  handler Open(inner: use ReadFile): ReadFile {
    init(path: String) { Self(inner: Files.Open(path)) }
    fn read(max) {
      console <- Console
      console.print_line("read")
      self.inner.read(max)
    }
  }
}

handler Opener(f: use ReadFile): Console {
  init { Self(f: Files.Open("a")) }
  fn print_line(s) { () }
}

fn traced() -> Int fails Missing uses { Files, Console } {
  with TracedFiles {
    with f = Files.Open("a") { f.read(1) }
  }
}

fn opener() -> () fails Missing uses { Files } {
  console <- Console
  with Opener() { console.print_line("x") }
}
"#));
}

/// E4104 (a handler member with parameters written without arguments in a layer), E4105 (a bound
/// layer), E4106, E4011, E4001 and E4002 for handler members. An item without a name that opens a
/// handler member is not E4105 (`[effect.with]`, `[effect.layer]`).
#[test]
fn handler_member_errors() {
    insta::assert_snapshot!(run(r#"
handler Out: Console {
  fn print_line(s) { () }
}

layer App {
  Out
}

layer Bad {
  Files.Open
}

handler NoOpen: Files {
}

handler Twice: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read(max) { max }
  }
}

handler WrongParams: Files {
  handler Open(path: Int): ReadFile {
    init(path: Int) { Self(path:) }
    fn read(max) { max }
  }
}

handler NoInit: Files {
  handler Open: ReadFile {
    fn read(max) { max }
  }
}

handler WrongEffect: Files {
  handler Open(): Console {
    init(path: String) { Self() }
    fn print_line(s) { () }
  }
}

fn f() -> () fails Missing uses { Files } {
  x = Files.Open("a")
  with Files.Open("b") { () }
  with y = App() { () }
  ()
}
"#));
}

/// A handler member without `suspend` checks the init and the release of its inner handlers as
/// the body of an fn operation (E4303), and an effect with a `suspend handler` member is not
/// Immediate (E4302, `[type.effect-bound]`).
#[test]
fn suspending_handler_members() {
    insta::assert_snapshot!(run(r#"
effect Clock {
  suspend fn sleep(ms: Int) -> ()
}

effect Slow {
  suspend handler Open(path: String): ReadFile
}

effect Quick {
  handler Open(path: String): ReadFile
}

handler BadQuick: Quick {
  handler Open(path: String): ReadFile {
    init(path: String) {
      clock <- Clock
      clock.sleep(1)
      Self(path:)
    }
    release {
      clock <- Clock
      clock.sleep(1)
    }
    fn read(max) { max }
  }
}

handler GoodSlow: Slow {
  handler Open(path: String): ReadFile {
    init(path: String) {
      clock <- Clock
      clock.sleep(1)
      Self(path:)
    }
    release {
      clock <- Clock
      clock.sleep(1)
    }
    fn read(max) { max }
  }
}

fn on_click[R: Immediate](f: fn() -> () uses { R }) -> () { () }

fn g() -> () uses { Quick, Slow } {
  on_click(|| with f = Quick.Open("a") { () })
  on_click(|| with f = Slow.Open("a") { () })
}
"#));
}

/// A capability of a parameter of the init counts as its effect there (E4303, `[effect.decl]`):
/// calling a suspend fn through it, or a function given it, may suspend.
#[test]
fn members_that_wait_through_a_parameter_of_init() {
    insta::assert_snapshot!(run(r#"
effect Clock {
  suspend fn sleep(ms: Int) -> ()
  fn now() -> Int
}

effect Quick {
  handler Open(clock: use Clock): ReadFile
}

fn wait(clock: use Clock) { clock.sleep(1) }

handler Sleeps: Quick {
  handler Open: ReadFile {
    init(clock: use Clock) {
      clock.sleep(1)
      wait(clock)
      Self
    }
    fn read(max) { max }
  }
}

handler Reads: Quick {
  handler Open(at: Int): ReadFile {
    init(clock: use Clock) { Self(at: clock.now()) }
    fn read(max) { max }
  }
}
"#));
}

/// An item without a name that opens a `suspend handler` member, and the right of `by` that opens
/// one, may suspend in the body of an fn operation (E4303, `[effect.decl]`). It does only when it
/// is opened: a later item that overrides it leaves it unopened (`[effect.with]`), even where the
/// body requires an effect that is not Immediate.
#[test]
fn suspending_member_items_without_a_name() {
    insta::assert_snapshot!(run(r#"
effect Slow {
  suspend handler Open(path: String): ReadFile
}

effect Run {
  fn run() -> Int
}

handler Plain: ReadFile {
  fn read(max) { max }
}

fn first() -> Int uses { ReadFile } {
  file <- ReadFile
  file.read(1)
}

# Slow, which is not Immediate, is in the R of the body.
fn count() -> Int uses { Slow } { 0 }

handler Overridden: Run {
  fn run() { with Slow.Open("a"), Plain { first() + count() } }
}

handler Opened: Run {
  fn run() { with Plain, Slow.Open("a") { first() } }
}

effect Source of ReadFile

fn source() -> Int uses { Source } {
  file <- Source
  file.read(1)
}

handler Labelled: Run {
  fn run() { with Source by Slow.Open("a") { source() } }
}
"#));
}

/// A capability in a field of `self` is a requirement of the handler, and counts as its effect
/// for suspension: an fn operation that calls a suspend fn through a field is E4303. In
/// release, a suspend fn called that way also makes Async a requirement, so that the `with` shows
/// that leaving it may suspend (`[effect.use]`). A field bound to a local variable first is the
/// same (#866).
#[test]
fn capability_fields_and_suspension() {
    insta::assert_snapshot!(run(r#"
effect Slow {
  suspend fn wait() -> Int
}

effect Quick {
  fn get() -> Int
}

handler Through(inner: use Slow): Quick {
  init(inner: use Slow) { Self(inner:) }
  fn get() { self.inner.wait() }
}

handler Closing(inner: use Slow): Console {
  init(inner: use Slow) { Self(inner:) }
  release { _ = self.inner.wait() }
  fn print_line(s) { () }
}

fn closing(s: use Slow) -> () {
  console <- Console
  with Closing(inner: s) { console.print_line("x") }
}

handler ThroughLocal(inner: use Slow): Quick {
  init(inner: use Slow) { Self(inner:) }
  fn get() {
    p = self.inner
    p.wait()
  }
}

handler ClosingLocal(inner: use Slow): Console {
  init(inner: use Slow) { Self(inner:) }
  release {
    p = self.inner
    _ = p.wait()
  }
  fn print_line(s) { () }
}

fn closing_local(s: use Slow) -> () {
  console <- Console
  with ClosingLocal(inner: s) { console.print_line("x") }
}
"#));
}

/// An item without a name that opens a handler member provides effects(M) by name in the body
/// (`[effect.with]`, `[type.rules]`): `(Re ∖ effects(M)) ∪ { E } ∪ Ra`, with `{ c }` for
/// `c.M(a)` and `{ L }` for `L.M(a)` through a label. Both effects of a member of several
/// effects are provided, and no label of them (`[effect.label]`).
/// The E of the init of M is the E of the `with`.
#[test]
fn member_items_without_a_name() {
    insta::assert_snapshot!(run(r#"
effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

effect Db {
  handler Lock(path: String): Query + Execute
}

effect Audit of Files

effect Traced of ReadFile

fn first() -> Int uses { ReadFile } {
  file <- ReadFile
  file.read(1)
}

fn traced() -> Int uses { Traced } {
  file <- Traced
  file.read(2)
}

fn by_effect(path: String) {
  with Files.Open(path) { first() }
}

fn by_capability(fs: use Files) {
  with fs.Open("a") { first() }
}

fn by_label() {
  with Audit.Open("a") { first() }
}

fn several() {
  with Db.Lock("a") {
    execute <- Execute
    query <- Query
    execute.execute("b")
    query.query("c")
  }
}

fn not_the_label() {
  with Files.Open("a") { first() + traced() }
}

fn provided_here() {
  with MemFiles, Files.Open("a") { first() } escape {
    Missing -> 0
  }
}
"#));
}

/// An item without a name that opens a handler member takes part in the precedence among the
/// items without a name (`[effect.with]`): a later item that provides the same effect overrides
/// it, and then M is not opened (its init's E, its arguments' E and R, and the requirement of
/// Files are not those of the `with`); it overrides an earlier item. Its effects meet the
/// requirements of the other items of the same `with`, in either order (`[dyn.with]`). An
/// overridden item does not use the label it opens M through, so W4201 for that label when
/// nothing else uses it (`[effect.label]`). A named item that opens a handler member provides
/// nothing by name.
#[test]
fn member_items_and_precedence() {
    insta::assert_snapshot!(run(r#"
error Bad

effect Audit of Files

fn arg() -> String fails Bad uses { Console } { "a" }

handler Plain: ReadFile {
  fn read(max) { max }
}

handler Counting: Console {
  fn print_line(s) {
    file <- ReadFile
    _ = file.read(1)
  }
}

fn first() -> Int uses { ReadFile } {
  file <- ReadFile
  file.read(1)
}

fn overridden() {
  with Files.Open(arg()), Plain { first() }
}

fn overriding() -> Int fails Missing uses { Files } {
  with Plain, Files.Open("a") { first() }
}

fn meets_after() -> () fails Missing uses { Files } {
  with Files.Open("a"), Counting {
    console <- Console
    console.print_line("x")
  }
}

fn meets_before() -> () fails Missing uses { Files } {
  with Counting, Files.Open("a") {
    console <- Console
    console.print_line("x")
  }
}

fn named() -> Int fails Missing uses { Files, ReadFile } {
  with f = Files.Open("a") { first() + f.read(1) }
}

fn label_overridden() -> Int {
  with Audit by MemFiles, Audit.Open("a"), Plain { first() }
}

fn label_used() -> Int fails Missing uses { Files } {
  with Audit by Files, Audit.Open("a") { first() }
}
"#));
}

/// `X by F.M(a)` and `X by c.M(a)` open M and serve X with the handler opened
/// (`[effect.label]`, `[type.rules]`): the item provides only X, an effect or a label, not
/// effects(M), and requires F or c. E4203 when
/// effects(M) does not contain the effect of X, E4204 for `by` written twice for X,
/// W4201 when X is never used. A member with parameters written without arguments is E4104, without a name
/// and on the right of `by`.
#[test]
fn member_items_right_of_by() {
    insta::assert_snapshot!(run(r#"
effect Query {
  fn query(sql: String) -> Int
}

effect Execute {
  fn execute(sql: String) -> ()
}

effect Db {
  handler Lock(path: String): Query + Execute
}

effect Source of ReadFile

effect Reads of Query

effect Traced of ReadFile

fn copy() -> Int uses { Source } {
  file <- Source
  file.read(1)
}

fn first() -> Int uses { ReadFile } {
  file <- ReadFile
  file.read(1)
}

fn by_effect(path: String) {
  with Source by Files.Open(path) { copy() }
}

fn by_capability(fs: use Files) {
  with Source by fs.Open("a") { copy() }
}

fn not_by_name() {
  with Source by Files.Open("a") { copy() + first() }
}

fn of_several() {
  with Reads by Db.Lock("a") {
    reads <- Reads
    reads.query("b")
  }
}

fn the_effect_itself(fs: use Files) {
  with ReadFile by fs.Open("a") { first() + copy() }
}

fn one_of_several() {
  with Execute by Db.Lock("a") {
    execute <- Execute
    execute.execute("b")
    query <- Query
    query.query("c")
  }
}

fn mismatch() {
  with Source by Db.Lock("a") { copy() }
}

fn twice() {
  with Source by Files.Open("a"), Source by Files.Open("b") { copy() }
}

fn unused() {
  with Source by Files.Open("a") { 0 }
}

fn traced() -> Int uses { Traced } {
  file <- Traced
  file.read(1)
}

fn not_another_label() {
  with Source by Files.Open("a") { copy() + traced() }
}

fn no_args() {
  with Files.Open { first() }
  with Source by Files.Open { copy() }
}
"#));
}

/// Type arguments on a handler member item are counted against the type parameters of the
/// effect that declares the member (E3101, #1651), as for a handler item.
#[test]
fn member_item_type_arg_count() {
    insta::assert_snapshot!(run(r#"
effect Gauge {
  fn read() -> Int
}

effect Factory {
  handler Open(): Gauge
}

handler Fixed: Factory {
  handler Open(): Gauge {
    init { Self() }
    fn read() { 9 }
  }
}

fn excess() { with Factory.Open[Int]() { () } }

effect Source[T] {
  fn get() -> T
}

effect Maker[A] {
  handler Open(): Source[A]
}

handler FixedMaker: Maker[Int] {
  handler Open(): Source[Int] {
    init { Self() }
    fn get() { 1 }
  }
}

fn too_many() { with Maker.Open[String, Bool]() { () } }

fn right_count() { with Maker.Open[Int]() { () } }
"#));
}

/// `L by F.M(a)` where M belongs to an effect with type parameters that the arguments do not
/// determine (`[effect.label]`): effects(M) fit the underlying effect of L, so the item provides L
/// and requires F for the type arguments of L. Without a name, effects(M) fit the effects the body
/// uses.
#[test]
fn member_items_right_of_by_with_type_parameters() {
    insta::assert_snapshot!(run(r#"
effect Log[T] {
  fn put(x: T) -> ()
}

effect Store[T] {
  handler Logger(): Log[T]
}

effect IntLog of Log[Int]

fn logs() uses { IntLog } {
  l <- IntLog
  l.put(3)
}

fn puts() uses { Log[Int] } {
  l <- Log[Int]
  l.put(4)
}

fn by_effect() {
  with IntLog by Store.Logger() { logs() }
}

fn named() {
  with l = Store.Logger() { l.put(1) }
}

fn without_a_name() {
  with Store.Logger() { puts() }
}
"#));
}

/// The init of an inner handler takes the capability parameters of a handler member of an effect
/// with type parameters as the member declares them (`[effect.handler]`, #1072): with the type
/// parameter of the handler, with a type argument, and after another parameter. A capability of
/// another effect is still E4011.
#[test]
fn capability_parameters_of_members_with_type_parameters() {
    insta::assert_snapshot!(run(r#"
effect Counter {
  fn next() -> Int
}

effect Source[T] {
  fn get() -> T
}

effect Sources[T] {
  handler Open(src: use Counter, v: T): Source[T]
  handler Late(v: T, src: use Counter): Source[T]
}

handler Mem[T]: Sources[T] {
  handler Open(v: T, src: use Counter): Source[T] {
    init(src: use Counter, v: T) { Self(v:, src:) }
    fn get() { self.v }
  }
  handler Late(v: T): Source[T] {
    init(v: T, src: use Counter) { Self(v:) }
    fn get() { self.v }
  }
}

handler Strings: Sources[String] {
  handler Open(v: String): Source[String] {
    init(src: use Counter, v: String) { Self(v:) }
    fn get() { self.v }
  }
  handler Late(v: String): Source[String] {
    init(v: String, src: use Console) { Self(v:) }
    fn get() { self.v }
  }
}

fn opened(c: use Counter) -> Int {
  with Mem[Int] {
    with r = Sources.Open(c, 1) { r.get() }
  }
}
"#));
}

/// The effects after the `:` of a handler member follow the same rules as the head of a handler
/// (`[effect.decl]`, `[effect.handler]`): labels, host effects, host kinds, External and built-in
/// effects are E4003, and a repeated effect or two effects sharing an operation or handler member
/// name are E4012. Invalid effects are left out so opening the member neither makes a capability
/// of a label nor triggers secondary W4201 or E4011 diagnostics.
#[test]
fn handler_member_invalid_effects() {
    insta::assert_snapshot!(render_bodies(
        r#"
import Std.Queue.{Queue}
import Std.Semaphore.{Permit}
import Std.State.{State}
import Std.Task.{Tasks}

effect Log {
  fn write(s: String) -> ()
}

effect Audit of Log

effect OtherLog {
  fn write(s: String) -> ()
}

effect HasSubA {
  handler Sub(): Log
}

effect HasSubB {
  handler Sub(): OtherLog
}

effect Bad {
  handler OpenAudit(): Audit
  handler OpenAsync(): Async
  handler OpenHost(): ProcessHost
  handler OpenExt(): External
  handler OpenDef(): Queue[Int]
  handler OpenPerm(): Permit
  handler OpenGroup(): Tasks[{}, {}]
  handler OpenDup(): Log + Log
  handler OpenClash(): Log + OtherLog
  handler OpenMemberClash(): HasSubA + HasSubB
  handler OpenStates(): State[Int] + State[String]
  handler OpenMix(): Log + Audit
}

effect OnlyAudit {
  handler OpenAudit(): Audit
}

handler MemOnlyAudit: OnlyAudit {
  handler OpenAudit: Log {
    init { Self }
    fn write(s) { () }
  }
}

fn use_bad() uses { Bad } {
  with Bad.OpenAudit() { () }
  with a = Bad.OpenAudit() { () }
  with x = Bad.OpenMix() { x.write("ok") }
}
"#
    ));
}

/// An effect after the `:` of a handler member that does not resolve is left out, and the
/// member still opens the effects that resolved (`[effect.decl]`): `x` is `use Log`, so calling
/// `write` on it reports nothing more than the unresolved name.
#[test]
fn handler_member_unresolved_effect() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Log {
  fn write(s: String) -> ()
}

effect Files {
  handler Open(): Log + Nope
}

fn use_files() uses { Files } {
  with x = Files.Open() { x.write("a") }
}
"#
    ));
}

/// A type parameter of an effect written only in the `fails` or `uses` of a function type in the
/// parameters of a handler member, or in a type argument of an effect after its `:`, would be a
/// set, so it is E4009 (`[effect.decl]`), as in the parameters of an operation. The member is read
/// with the parameter as a set, so nothing else is reported. Written also as an ordinary type,
/// it is the type of a single error.
#[test]
fn handler_member_type_params_used_as_sets() {
    insta::assert_snapshot!(render_bodies(
        r#"
effect Log {
  fn write(s: String) -> ()
}

effect Box[T] {
  fn get() -> T
}

effect ParamFails[E] {
  handler Open(f: fn() -> () fails E): Log
}

effect ParamUses[R] {
  handler Open(f: fn() -> () uses R): Log
}

effect ArgFails[E] {
  handler Open(): Box[fn() -> () fails E]
}

effect ArgUses[R] {
  handler Open(): Box[fn() -> () uses R]
}

effect Single[E] {
  handler Open(x: E, f: fn() -> () fails E): Log
}
"#
    ));
}

/// The kind of a type parameter of an effect is decided from the whole effect (`[effect.decl]`):
/// written as an ordinary type in an operation and in the `fails` of a function type in a
/// handler member, or the other way round, it is the type of a single error in both, and the
/// type argument `Boom` takes its place in each. The init of an inner handler takes the
/// parameters of its handler member with `Boom` in place of the single error (no E4011), and
/// may fail with it where the member declares `fails E`.
#[test]
fn single_error_type_param_across_operations_and_members() {
    insta::assert_snapshot!(render_bodies(
        r#"
error Boom

effect Log {
  fn write(s: String) -> ()
}

effect InMember[E] {
  fn put(x: E) -> ()
  handler Open(f: fn() -> () fails E): Log
}

effect InOperation[E] {
  handler Open(x: E): Log
  fn run(f: fn() -> () fails E) -> ()
}

effect Within[E] {
  handler Open(x: E, f: fn() -> () fails E): Log fails E
}

handler Quiet: InMember[Boom] {
  fn put(x) { () }
  handler Open(g: fn() -> () fails Boom): Log {
    init(f: fn() -> () fails Boom) { Self(g: f) }
    fn write(s) { () }
  }
}

handler Still: InOperation[Boom] {
  handler Open: Log {
    init(x: Boom) { Self }
    fn write(s) { () }
  }
  fn run(f) { () }
}

handler Inside: Within[Boom] {
  handler Open: Log {
    init(x: Boom, f: fn() -> () fails Boom) {
      f()
      Self
    }
    fn write(s) { () }
  }
}

fn boom() -> () fails Boom {
  fail Boom
}

fn opened() {
  with Quiet {
    with l = InMember.Open(boom) { l.write("a") }
  }
}

fn ran() {
  with Still {
    b <- InOperation[Boom]
    b.run(boom)
  }
}

fn within() -> () fails Boom {
  with Inside {
    with l = Within.Open(Boom, boom) { l.write("a") }
  }
}
"#
    ));
}
