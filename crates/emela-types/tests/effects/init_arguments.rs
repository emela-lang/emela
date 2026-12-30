//! Arguments of init in `with` items and layers.

use super::{render_effects, render_handlers};

/// `[effect.with]`: the arguments of init are evaluated outside the `with`, so the items of the
/// same `with` do not provide their R, and the R of the arguments of a handler that is not
/// overridden is added to the R of the `with` (`[type.rules]`). The arguments of a handler a
/// later item overrides are not evaluated: their R is not added. `L by H(...)` is the same
/// (`[effect.label]`).
#[test]
fn init_arguments_are_evaluated_outside_the_with() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Config {
  fn url() -> String
}

effect Kv {
  fn get(key: String) -> String
}

effect AuditKv of Kv

handler EnvConfig: Config {
  fn url() { "kv://" }
}

handler RemoteKv(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

handler FakeKv: Kv {
  fn get(key) { "" }
}

fn own_config() {
  config <- Config
  kv <- Kv
  with EnvConfig, RemoteKv(url: config.url()) { kv.get("a") }
}

fn overridden() {
  config <- Config
  kv <- Kv
  with RemoteKv(url: config.url()), FakeKv { kv.get("a") }
}

fn label() {
  audit_kv <- AuditKv
  config <- Config
  with AuditKv by RemoteKv(url: config.url()) { audit_kv.get("a") }
}

fn main() {
  with EnvConfig {
    config <- Config
    kv <- Kv
    with EnvConfig, RemoteKv(config.url()) { kv.get("a") }
  }
}
"#
    ));
}

/// `[effect.layer]`: the arguments of a layer's items are pure. Function calls are allowed; `use`
/// is E4301, with the help to list the handler after the layer.
#[test]
fn layer_arguments_are_pure() {
    insta::assert_snapshot!(render_handlers(
        r#"
effect Config {
  fn url() -> String
}

effect Kv {
  fn get(key: String) -> String
}

handler RemoteKv(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

const HOST: String = "kv"

fn url_of(host: String) -> String { "kv://#{host}" }

layer Plain {
  RemoteKv(url: url_of(HOST))
}

layer Impure {
  RemoteKv(url: {
    config <- Config
    config.url()
  })
}

fn main() {
  kv <- Kv
  with Plain() { kv.get("a") }
}
"#
    ));
}

/// `[effect.handler]`: a handler whose init takes parameters needs arguments (E4104), and
/// anything else takes none (E4104, `with H()` included for a handler without init). The arguments are checked as those of
/// a call (E3101, E3103, E3104, E3001), also for a handler a later item overrides. The
/// parameters of init need types (E3006).
#[test]
fn init_argument_errors() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Kv {
  fn get(key: String) -> String
}

effect AuditKv of Kv

handler RemoteKv(url: String): Kv {
  init(url: String, retries: Int) { Self(url:) }
  fn get(key) { self.url }
}

handler FakeKv: Kv {
  fn get(key) { "" }
}

handler Untyped(url: String): Kv {
  init(url) { Self(url:) }
  fn get(key) { self.url }
}

layer AppLive {
  FakeKv
}

layer Missing {
  RemoteKv
}

fn f() {
  kv <- Kv
  with RemoteKv { kv.get("a") }
  audit_kv <- AuditKv
  with AuditKv by RemoteKv { audit_kv.get("a") }
  with FakeKv() { kv.get("a") }
  with FakeKv(1) { kv.get("a") }
  with AppLive(1) { kv.get("a") }
  with AuditKv(1) by FakeKv { audit_kv.get("a") }
  with RemoteKv("a") { kv.get("a") }
  with RemoteKv("a", 1, 2) { kv.get("a") }
  with RemoteKv(url: "a", tries: 1) { kv.get("a") }
  with RemoteKv("a", url: "b") { kv.get("a") }
  with RemoteKv(url: 1, retries: 1), FakeKv { kv.get("a") }
}
"#
    ));
}

/// `[effect.handler]`: `H(...)` at a `with` is a call of init, not a construction of the
/// handler value, so it is not E4005; constructing the value outside init still is.
#[test]
fn init_arguments_do_not_construct() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Kv {
  fn get(key: String) -> String
}

handler RemoteKv(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

fn ok() {
  kv <- Kv
  with RemoteKv(url: "a") { kv.get("a") }
}

fn bad() {
  RemoteKv(url: "a")
}
"#
    ));
}

/// `[effect.handler]`, `[effect.use]`: a capability value cannot be passed as an argument of init
/// (no parameter type holds it), and a closure that captures one can.
#[test]
fn capabilities_in_init_arguments() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Config {
  fn url() -> String
}

effect Kv {
  fn get(key: String) -> String
}

handler LazyKv(url: fn() -> String uses { Config }): Kv {
  init(url: fn() -> String uses { Config }) { Self(url:) }
  fn get(key) { (self.url)() }
}

handler TakesString(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

fn closure() {
  c <- Config
  kv <- Kv
  with LazyKv(url: || c.url()) { kv.get("a") }
}

fn value() {
  with c = Config {
    kv <- Kv
    with TakesString(url: c) { kv.get("a") }
  }
}
"#
    ));
}

/// `[effect.handler]`, `[effect.layer]`: a handler listed in a layer without arguments needs them
/// when its init takes parameters (E4104), also in a layer no `with` names and in a layer where
/// no other item has arguments.
#[test]
fn layer_items_need_init_arguments() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Kv {
  fn get(key: String) -> String
}

effect Log {
  fn info(msg: String) -> ()
}

handler RemoteKv(url: String): Kv {
  init(url: String) { Self(url:) }
  fn get(key) { self.url }
}

handler QuietLog: Log {
  fn info(msg) { () }
}

layer Unused {
  RemoteKv
}

layer Missing {
  QuietLog
  RemoteKv
}

fn main() {
  kv <- Kv
  with Missing() { kv.get("a") }
}
"#
    ));
}

/// `[effect.with]`, spec 8.1, 8.7: the arguments of a handler a later item overrides are not
/// evaluated, so a call in them that may suspend is not reported in an fn operation (E4303).
#[test]
fn overridden_init_arguments_do_not_run() {
    insta::assert_snapshot!(render_effects(
        r#"
effect Clock {
  suspend fn wait() -> Int
  fn now() -> Int
}

effect Kv {
  fn get(key: String) -> String
}

handler Slow(ms: Int): Kv {
  init(ms: Int) { Self(ms:) }
  fn get(key) { "" }
}

handler Kept(k: fn(Int) -> ()): Kv {
  init(k: fn(Int) -> ()) { Self(k:) }
  fn get(key) { "" }
}

handler Fast: Kv {
  fn get(key) { "" }
}

handler Ticking: Clock {
  fn wait() {
    with Kept(k: |_| ()), Fast { 1 }
  }
  fn now() {
    clock <- Clock
    clock.wait()
    kv <- Kv
    with Slow(ms: clock.wait()), Fast { kv.get("a") }
    1
  }
}
"#
    ));
}
