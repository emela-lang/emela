//! Layers, labels and bound items.

use super::render_handlers;

/// Layers (spec 8.5): contents are handlers or other layers. Initialization order follows
/// dependencies, and unmet dependencies remain in the R of `with`. Two handlers providing the same
/// effect (E4102), mutual inclusion (E4103) and dependency cycles (E4101) are reported at the
/// layer declaration. In `with AppLive, FixedClock` the later one wins.
#[test]
fn layers() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Config {
  fn db_url() -> String
}

effect Users {
  fn find(id: Int) -> String
}

effect Logger {
  fn info(msg: String) -> ()
}

effect Clock {
  fn now() -> Int
}

effect Ping {
  fn ping() -> ()
}

effect Pong {
  fn pong() -> ()
}

handler EnvConfig: Config {
  fn db_url() { "x" }
}

handler ConsoleLogger: Logger {
  fn info(msg) { () }
}

handler SilentLogger: Logger {
  fn info(msg) { () }
}

handler FixedClock: Clock {
  fn now() { 0 }
}

handler RealClock: Clock {
  fn now() {
    (use Logger).info("now")
    1
  }
}

handler DbUsers(url: String): Users {
  init { Self(url: (use Config).db_url()) }
  fn find(id) {
    (use Logger).info(self.url)
    self.url
  }
}

handler HPing: Ping {
  fn ping() { (use Pong).pong() }
}

handler HPong: Pong {
  fn pong() { (use Ping).ping() }
}

layer Base {
  ConsoleLogger
  RealClock
}

layer AppLive {
  DbUsers()
  Base()
  EnvConfig
}

layer Partial {
  DbUsers()
  ConsoleLogger
}

layer Dup {
  ConsoleLogger
  SilentLogger
}

layer DupNested {
  Dup()
  Base()
}

layer Twice { ConsoleLogger, ConsoleLogger }

layer LoopA { LoopB() }

layer LoopB { LoopA() }

layer PingPong {
  HPing
  HPong
}

fn main() {
  with AppLive() { (use Users).find(1) }
}

fn partial() {
  with Partial() { (use Users).find(1) }
}

fn test_override() {
  with AppLive(), FixedClock { (use Clock).now() }
}

fn later_wins() {
  with ConsoleLogger, SilentLogger { (use Logger).info("x") }
}

fn ping_pong() {
  with PingPong() { (use Ping).ping() }
}

fn loops() {
  with LoopA() { () }
}
"#
    ));
}

/// Labels (issue #255). `with L` provides the base from `L`; `L by P` provides `L`; a provider
/// of the base also provides the labels declared `default` that the body uses. A label's R holds
/// the label until something provides it.
#[test]
fn labels() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Log {
  fn log(msg: String) -> ()
}

effect Clock {
  suspend fn sleep(ms: Int) -> ()
}

effect Audit of Log
effect Debug of Log default
effect Other of Log
effect Ticks of Clock

handler PrintLog: Log {
  fn log(msg) { () }
}

handler Tagged: Log {
  fn log(msg) { (use Other).log(msg) }
}

fn a() { (use Log).log("a") }

fn c() {
  with Audit { a() }
  with Debug { a() }
}

fn direct() { (use Audit).log("x") }

fn run_hidden(f: fn() -> ()) { with PrintLog { f() } }

fn main() {
  with PrintLog, Audit by Log { c() }
  with PrintLog, Audit by PrintLog, Debug by Tagged, Other by Log { c() }
  with Audit by PrintLog { direct() }
  with PrintLog, Audit by Log { with Other by Audit { run_hidden(|| (use Other).log("y")) } }
}

fn ticks[R: Immediate](f: fn() -> () uses { R }) { f() }

fn sleeps() { ticks(|| (use Ticks).sleep(1)) }
"#
    ));
}

/// Misused labels (issue #255): bases that cannot be used (E4201), effects that are not labels
/// (E4202), providers of another effect (E4203), two providers for a label (E4204), and handlers
/// of labels (E4003).
#[test]
fn label_errors() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Log {
  fn log(msg: String) -> ()
}

effect Other {
  fn other() -> ()
}

effect Audit of Log
effect Nested of Audit
effect Bad of Async

handler PrintLog: Log {
  fn log(msg) { () }
}

handler OtherH: Other {
  fn other() { () }
}

handler AuditH: Audit {
  fn log(msg) { () }
}

fn a() { (use Log).log("a") }

fn uses_audit() { (use Audit).log("x") }

fn main() {
  with Log { a() }
  with Log by PrintLog { a() }
  with PrintLog, Audit by OtherH { uses_audit() }
  with PrintLog, Audit by PrintLog, Audit by Log { uses_audit() }
}

fn undefault() {
  with PrintLog { uses_audit() }
}

fn unused(f: fn() -> ()) {
  with PrintLog, Audit by PrintLog { a() }
  with PrintLog, Audit by PrintLog { f() }
}
"#
    ));
}

/// Labels of an effect with type arguments (issue #255): the label's operations are typed with
/// the base's arguments, and the right of `by` may carry arguments too.
#[test]
fn labels_of_generic_effects() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Box[T] {
  fn get() -> T
}

effect Hits of Box[Int]
effect Names of Box[String] default
effect Bare of Box

handler IntBox: Box[Int] {
  fn get() { 1 }
}

handler StrBox: Box[String] {
  fn get() { "s" }
}

fn hits() -> Int { (use Hits).get() + 1 }

fn name() -> String { (use Names).get() }

fn main() {
  with Hits by IntBox { hits() }
  with IntBox, Hits by Box[Int] { hits() }
  with StrBox { name() }
  with IntBox { name() }
  with Hits by StrBox { hits() }
  with IntBox, Hits by Box[String] { hits() }
  with IntBox, Hits by Box { hits() }
}
"#
    ));
}

/// `[effect.with]`: a bound item makes its capability and provides nothing by name, whether it
/// is a handler, a handler of several effects or a label plugged into a handler. The body's uses
/// by name are left to the withs around it, and a requirement of another item of the same `with`
/// is not met by it. It provides no label declared `default` (`[effect.label]`). It is never
/// overridden and does not override an unbound item, so both are initialized, and the E
/// of its init and of its arguments are in the E of the `with` (`[type.rules]`).
#[test]
fn bound_items_provide_nothing_by_name() {
    insta::assert_snapshot!(render_handlers(
        r##"
effect Db {
  fn name() -> String
}

effect Clock {
  fn now() -> Int
}

effect Side of Db

effect Names of Db default

error Down

handler PrimaryDb: Db {
  fn name() { "primary" }
}

fn probe(n: Int) -> () fails Down { if n > 0 { fail Down } else { () } }

handler ReplicaDb: Db {
  init {
    probe(0)
    Self
  }

  fn name() { "replica" }
}

handler Both: Db + Clock {
  fn name() { "both" }
  fn now() { 0 }
}

handler NeedsDb: Clock {
  fn now() {
    _ = (use Db).name()
    0
  }
}

fn write_side() -> String uses { Db } { (use Db).name() }

fn names() -> String uses { Names } { (use Names).name() }

fn show(side: use Side) -> String { side.name() }

fn now() -> Int uses { Clock } { (use Clock).now() }

fn left_to_caller() {
  with replica = ReplicaDb() { "#{replica.name()} #{write_side()}" }
}

fn outer() {
  with PrimaryDb {
    with replica = ReplicaDb() { "#{replica.name()} #{write_side()}" }
  }
}

fn several() {
  with both = Both { "#{both.name()} #{now()}" }
}

fn label() {
  with side = Side by ReplicaDb() { "#{show(side)} #{write_side()}" }
}

fn no_default() {
  with replica = ReplicaDb() { names() }
}

fn requirement() {
  with replica = ReplicaDb(), NeedsDb { now() }
}

fn never_overridden() {
  with PrimaryDb, a = ReplicaDb(), b = PrimaryDb {
    "#{a.name()} #{b.name()} #{write_side()}"
  }
}
"##
    ));
}

/// `[effect.with]`, `[effect.label]`: a label item that makes no handler (`L by P` where P is an
/// effect or a label) cannot be bound to a name (E4105); an unbound one is unchanged. `x = L`
/// binds the capability that provides L by name. Two bound items of one label are not E4204, and a bound label item is never
/// W4201: it provides nothing by name, so the label is used through its capability.
#[test]
fn bound_label_items() {
    insta::assert_snapshot!(render_handlers(
        r##"
effect Db {
  fn name() -> String
}

effect Side of Db

effect Other of Db

handler PrimaryDb: Db {
  fn name() { "primary" }
}

handler ReplicaDb: Db {
  fn name() { "replica" }
}

fn bound_to_effect() -> String uses { Db } {
  with side = Side by Db { side.name() }
}

fn bound_to_label() -> String uses { Other } {
  with side = Side by Other { side.name() }
}

fn bound_alone() -> String uses { Side } {
  with db = Side { db.name() }
}

fn unbound() -> String uses { Db } {
  with Side by Db { (use Side).name() }
}

fn two_bound() -> String {
  with a = Side by PrimaryDb, b = Side by ReplicaDb { "#{a.name()} #{b.name()}" }
}

fn two_unbound() {
  with Side by PrimaryDb, Side by ReplicaDb { (use Side).name() }
}

fn bound_unused() {
  with side = Side by PrimaryDb { () }
}
"##
    ));
}

/// `[effect.layer]`, `[effect.with]`, `[type.rules]`: parameterized layers, nested layers,
/// empty parentheses, pure expressions combining parameters, partial vs full override of layer
/// arguments' E and R, and generic handler type argument inference from layer parameters.
#[test]
fn layer_parameters_and_overriding() {
    let out = render_handlers(
        r##"
error BadUrl

effect Env {
  fn get(k: String) -> String fails BadUrl
}

effect Db {
  fn url() -> String
}

effect Cache {
  fn binding() -> String
}

effect Store[A] {
  fn get() -> A
}

handler StaticDb(url: String): Db {
  init(url: String) { Self(url:) }
  fn url() { self.url }
}

handler StaticCache(binding: String): Cache {
  init(binding: String) { Self(binding:) }
  fn binding() { self.binding }
}

handler Memory[S](value: S): Store[S] {
  init(initial: S) { Self(value: initial) }
  fn get() { self.value }
}

layer EmptyParens() {
  StaticDb(url: "default")
}

layer AppLive(host: String, port: Int, kv: String) {
  StaticDb(url: "#{host}:#{port}")
  StaticCache(binding: kv)
}

layer Outer(h: String) {
  AppLive(host: h, port: 5432, kv: "k")
}

layer MemInt(n: Int) {
  Memory(initial: n)
}

fn partial_override() -> String fails BadUrl uses { Env } {
  with AppLive(host: (use Env).get("HOST"), port: 80, kv: "c"), StaticCache(binding: "override") {
    "#{(use Db).url()}:#{(use Cache).binding()}"
  }
}

fn full_override() -> String {
  with AppLive(host: (use Env).get("HOST"), port: 80, kv: "c"), StaticDb(url: "x"), StaticCache(binding: "y") {
    "#{(use Db).url()}:#{(use Cache).binding()}"
  }
}

fn use_empty_parens() -> String {
  with EmptyParens() { (use Db).url() }
}

fn use_nested() -> String {
  with Outer(h: "localhost") { (use Db).url() }
}

fn use_generic_inferred() -> Int {
  with MemInt(n: 42) { (use Store[Int]).get() }
}
"##,
    );
    // Zero diagnostics at all: `full_override` has empty E and R because every item of AppLive is overridden!
    let before_r = out.split("--- R\n").next().unwrap_or(&out);
    let diag_lines: Vec<&str> = before_r.lines().filter(|l| l.starts_with('`')).collect();
    assert!(
        diag_lines.is_empty(),
        "expected no diagnostics, got:\n{}",
        diag_lines.join("\n")
    );
    assert!(
        out.contains("partial_override: fn() -> String fails BadUrl uses { Env }\n"),
        "unexpected partial_override:\n{out}"
    );
    assert!(
        out.contains("full_override: fn() -> String\n"),
        "full_override should have empty E and R:\n{out}"
    );
    assert!(
        out.contains("use_empty_parens: fn() -> String\n"),
        "unexpected use_empty_parens:\n{out}"
    );
    assert!(
        out.contains("use_nested: fn() -> String\n"),
        "unexpected use_nested:\n{out}"
    );
    assert!(
        out.contains("use_generic_inferred: fn() -> Int\n"),
        "unexpected use_generic_inferred:\n{out}"
    );
}

/// `[effect.layer]`, `[effect.decl]`, `[type.rules]`: handler member items (`E.M(...)`, `E.M`,
/// `c.M(...)`) in layers, capability parameter forwarding through nested layers, member init
/// errors, and `suspend handler` member E4303 in a non-suspend operation.
#[test]
fn layer_handler_members_and_capabilities() {
    let out = render_handlers(
        r##"
error OpenErr

effect ReadFile {
  fn read() -> String
}

effect ScratchFile {
  fn name() -> String
}

effect Files {
  handler Open(path: String): ReadFile fails OpenErr
  handler Scratch(): ScratchFile
}

effect SyncOp {
  fn run() -> ()
}

effect AsyncRes {
  suspend handler Acquire(): ReadFile
}

handler MemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }
    fn read() { self.path }
  }
  handler Scratch(): ScratchFile {
    fn name() { "scratch" }
  }
}

handler FixedRead: ReadFile {
  fn read() { "fixed" }
}

layer InnerCap(f: use Files) {
  f.Scratch()
}

layer AppFiles(conf: String, fs: use Files) {
  MemFiles
  Files.Open(path: conf)
  InnerCap(f: fs)
}

layer UnmetFiles(conf: String) {
  Files.Open(path: conf)
}

layer ZeroParamMember {
  Files.Scratch()
}

layer SusLayer {
  AsyncRes.Acquire()
}

fn use_app_files() -> String fails OpenErr {
  with outer = MemFiles {
    with AppFiles(conf: "a.toml", fs: outer) {
      "#{(use ReadFile).read()}:#{(use ScratchFile).name()}"
    }
  }
}

fn use_unmet() -> String fails OpenErr uses { Files } {
  with UnmetFiles(conf: "b.toml") { (use ReadFile).read() }
}

fn use_zero_param() -> String uses { Files } {
  with ZeroParamMember() { (use ScratchFile).name() }
}

fn override_member_no_error() -> String {
  with UnmetFiles(conf: "b.toml"), FixedRead { (use ReadFile).read() }
}

fn missing_open_err() -> String uses { Files } {
  with UnmetFiles(conf: "b.toml") { (use ReadFile).read() }
}

handler BadSync: SyncOp {
  fn run() {
    with SusLayer() { () }
  }
}

handler OkSyncOverride: SyncOp {
  fn run() {
    with SusLayer(), FixedRead { () }
  }
}
"##,
    );
    assert!(
        out.contains("use_app_files: fn() -> String fails OpenErr\n"),
        "unexpected use_app_files:\n{out}"
    );
    assert!(
        out.contains("use_unmet: fn() -> String fails OpenErr uses { Files }\n"),
        "unexpected use_unmet:\n{out}"
    );
    assert!(
        out.contains("use_zero_param: fn() -> String uses { Files }\n"),
        "unexpected use_zero_param:\n{out}"
    );
    // `override_member_no_error` has neither `fails OpenErr` nor `uses { Files }` because `Files.Open` was overridden!
    assert!(
        out.contains("override_member_no_error: fn() -> String\n"),
        "override_member_no_error should have empty E and R:\n{out}"
    );
    // `missing_open_err` omits `fails OpenErr`, so E3201 MUST be reported for the layer member's init error!
    assert!(
        out.contains("unhandled errors OpenErr"),
        "missing E3201 for layer handler member init error:\n{out}"
    );
    // `BadSync` triggers SuspendingFnOp (E4303), while `OkSyncOverride` does not!
    assert_eq!(
        out.matches("SuspendingFnOp").count(),
        1,
        "expected exactly one SuspendingFnOp:\n{out}"
    );
}

/// `[effect.layer]`, `[diag.list]`: errors for layer parameters and handler member items:
/// E3006 (untyped param), E4104 (missing/unexpected layer args, missing member args), E4102
/// (duplicate effect with handler member), E4101 (cycle with handler member), E3201/E4301
/// (impure arg), E4403 (capability missing required effects).
#[test]
fn layer_parameters_and_member_errors() {
    let out = render_handlers(
        r#"
error Boom

effect EffA {
  fn a() -> ()
  handler MakeB(): EffB
}

effect EffB {
  fn b() -> ()
  handler MakeA(): EffA
}

effect ReadFile {
  fn read() -> String
}

effect Files {
  handler Open(path: String): ReadFile
}

handler HandA: EffA {
  fn a() { () }
  handler MakeB(): EffB {
    fn b() { () }
  }
}

handler FixedRead: ReadFile {
  fn read() { "x" }
}

fn failing() -> String fails Boom {
  fail Boom
}

layer Untyped(x) {
  HandA
}

layer NoParams {
  HandA
}

layer NeedsParams(x: String) {
  Files.Open(path: x)
}

layer DupWithMember {
  FixedRead
  Files.Open(path: "a")
}

layer DupMemberTwice {
  Files.Open(path: "a")
  Files.Open(path: "b")
}

layer CycleMember {
  EffA.MakeB()
  EffB.MakeA()
}

layer ImpureArg {
  Files.Open(path: failing())
}

layer NeedsBoth(c: use Files + ReadFile) {
  c.Open(path: "x")
}

fn bad_calls(fs: use Files) {
  with NeedsParams { () }
  with NoParams(1) { () }
  with NeedsBoth(c: fs) { () }
  with NeedsBoth { () }
}
"#,
    );
    let (before_r, after_r) = out.split_once("--- R\n").unwrap_or((&out, ""));
    let diag_lines: Vec<&str> = before_r.lines().filter(|l| l.starts_with('`')).collect();
    assert!(
        !diag_lines.iter().any(|l| l.contains("'0")) && !after_r.contains("'0"),
        "unbound capability param '0 should not leak when layer args are missing:\n{out}"
    );
    assert!(
        out.contains("MissingLayerParamType { layer: \"Untyped\", param: \"x\" }"),
        "missing E3006:\n{out}"
    );
    assert!(
        out.contains("MissingLayerArgs { layer: \"NeedsParams\", params: [\"x\"] }"),
        "missing E4104 MissingLayerArgs:\n{out}"
    );
    assert!(
        out.contains("UnexpectedInitArgs { name: \"NoParams\", kind: \"layer\", parens: true }"),
        "missing E4104 UnexpectedInitArgs:\n{out}"
    );
    assert!(
        out.contains("DuplicateLayerEffect { layer: \"DupWithMember\", effect: \"ReadFile\", first: \"FixedRead\", second: \"Files.Open\", items: (\"DupWithMember()\", \"Files.Open(...)\"), is_member: true }"),
        "missing E4102 DupWithMember:\n{out}"
    );
    assert!(
        out.contains("DuplicateLayerEffect { layer: \"DupMemberTwice\", effect: \"ReadFile\", first: \"Files.Open\", second: \"Files.Open\", items: (\"DupMemberTwice()\", \"Files.Open(...)\"), is_member: true }"),
        "missing E4102 DupMemberTwice:\n{out}"
    );
    assert!(
        out.contains("HandlerCycle { cycle: [\"EffA.MakeB\", \"EffB.MakeA\", \"EffA.MakeB\"] }"),
        "missing E4101 CycleMember:\n{out}"
    );
    assert!(
        out.contains(
            "unhandled errors Boom (in the arguments of `Files.Open` in layer `ImpureArg`)"
        ),
        "missing E3201 ImpureArg:\n{out}"
    );
    assert!(
        out.contains("MissingCapabilityEffects"),
        "missing E4403:\n{out}"
    );
}

/// `[effect.layer]`, `[effect.handler]`, `[type.rules]`: capability parameters passed through a
/// parameterized layer (and nested layers) to a handler's `init` are substituted into
/// `requires(H)`, init `fails`, and `LayerInfo.uses` instead of leaking unbound `'0`.
#[test]
fn layer_handler_init_capability_substitution() {
    let out = render_handlers(
        r##"
error ReadErr

effect Files {
  fn read() -> String fails ReadErr
}

effect Log {
  fn log(msg: String) -> ()
}

effect Cache {
  fn get() -> String
}

handler MemFiles: Files {
  fn read() { "ok" }
}

handler NoopLog: Log {
  fn log(msg) { () }
}

handler Wrap(cached: String): Cache {
  init(fs: use Files) {
    s = fs.read()
    Self(cached: s)
  }
  fn get() { self.cached }
}

layer Wrapped(fs: use Files) {
  Wrap(fs:)
}

layer Outer(fs: use Files) {
  Wrapped(fs:)
}

layer OuterSwapped(log: use Log, fs: use Files) {
  Wrapped(fs:)
}

fn direct_layer() -> String fails ReadErr {
  with fs = MemFiles {
    with Wrapped(fs:) { (use Cache).get() }
  }
}

fn nested_layer() -> String fails ReadErr {
  with fs = MemFiles {
    with Outer(fs:) { (use Cache).get() }
  }
}

fn swapped_nested_layer() -> String fails ReadErr {
  with log = NoopLog, fs = MemFiles {
    with OuterSwapped(log:, fs:) { (use Cache).get() }
  }
}

fn forwarded_cap(fs: use Files) -> String fails ReadErr {
  with Wrapped(fs:) { (use Cache).get() }
}
"##,
    );
    let before_r = out.split("--- R\n").next().unwrap_or(&out);
    let diag_lines: Vec<&str> = before_r.lines().filter(|l| l.starts_with('`')).collect();
    assert!(
        diag_lines.is_empty(),
        "expected no diagnostics, got:\n{}",
        diag_lines.join("\n")
    );
    assert!(
        out.contains("direct_layer: fn() -> String fails ReadErr\n"),
        "unexpected direct_layer:\n{out}"
    );
    assert!(
        out.contains("nested_layer: fn() -> String fails ReadErr\n"),
        "unexpected nested_layer:\n{out}"
    );
    assert!(
        out.contains("swapped_nested_layer: fn() -> String fails ReadErr\n"),
        "unexpected swapped_nested_layer:\n{out}"
    );
    assert!(
        out.contains("forwarded_cap: fn(use Files) -> String fails ReadErr uses { fs }\n"),
        "unexpected forwarded_cap:\n{out}"
    );
    // `OuterSwapped`'s `fs` is capability parameter 1, so `LayerInfo.uses` must substitute
    // `Wrap`'s `Bound(0)` to `Bound(1)` rather than leaving `'0`.
    assert!(
        out.contains("layer OuterSwapped: [Wrap] use '1\n"),
        "expected OuterSwapped LayerInfo.uses to be '1:\n{out}"
    );
}

/// `[effect.layer]`, `[effect.handler]`, `[type.rules]`: missing capability, missing init error,
/// and missing layer/init arguments for a handler taking a capability parameter inside a layer.
#[test]
fn layer_handler_init_capability_errors() {
    let out = render_handlers(
        r##"
error ReadErr

effect Files {
  fn read() -> String fails ReadErr
}

effect Cache {
  fn get() -> String
}

handler MemFiles: Files {
  fn read() { "ok" }
}

handler Wrap(cached: String): Cache {
  init(fs: use Files) {
    s = fs.read()
    Self(cached: s)
  }
  fn get() { self.cached }
}

layer Wrapped(fs: use Files) {
  Wrap(fs:)
}

layer MissingWrapArgs {
  Wrap
}

fn run_pure(f: fn() -> String fails ReadErr uses {}) -> String fails ReadErr {
  f()
}

fn missing_effect() -> String fails ReadErr uses {} {
  with Wrapped(fs: use Files) { (use Cache).get() }
}

fn missing_cap() -> String fails ReadErr {
  with fs = MemFiles {
    run_pure(|| { with Wrapped(fs:) { (use Cache).get() } })
  }
}

fn missing_init_err() -> String {
  with fs = MemFiles {
    with Wrapped(fs:) { (use Cache).get() }
  }
}

fn missing_layer_args() -> String fails ReadErr {
  with Wrapped { (use Cache).get() }
}
"##,
    );
    let before_r = out.split("--- R\n").next().unwrap_or(&out);
    let diag_lines: Vec<&str> = before_r.lines().filter(|l| l.starts_with('`')).collect();
    assert!(
        !diag_lines.iter().any(|l| l.contains("'0")),
        "unbound '0 should not leak into diagnostics:\n{}",
        diag_lines.join("\n")
    );
    // `missing_effect` must report `Files`, not `'0`.
    assert!(
        diag_lines
            .iter()
            .any(|l| l.contains("unhandled effects Files")),
        "expected E4301 naming `Files`:\n{}",
        diag_lines.join("\n")
    );
    // `missing_cap` must report `fs`, not `'0`.
    assert!(
        diag_lines
            .iter()
            .any(|l| l.contains("expected `uses {}`, found `uses { fs }`")),
        "expected effect set mismatch naming `fs`:\n{}",
        diag_lines.join("\n")
    );
    // `missing_init_err` must report `ReadErr` propagated from `Wrap.init`.
    assert!(
        diag_lines
            .iter()
            .any(|l| l.contains("unhandled errors ReadErr")),
        "expected E3201 for ReadErr:\n{}",
        diag_lines.join("\n")
    );
    // `missing_layer_args` reports E4104 without leaking `'0`.
    assert!(
        diag_lines
            .iter()
            .any(|l| l.contains("MissingLayerArgs { layer: \"Wrapped\", params: [\"fs\"] }")),
        "expected E4104 MissingLayerArgs:\n{}",
        diag_lines.join("\n")
    );
    // `MissingWrapArgs` has no capability parameters; its `LayerInfo.uses` must not keep `'0`.
    assert!(
        out.contains("layer MissingWrapArgs: [Wrap] use {}\n"),
        "expected MissingWrapArgs LayerInfo.uses to be empty:\n{out}"
    );
}
