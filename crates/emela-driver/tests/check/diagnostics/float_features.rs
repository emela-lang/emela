//! What a module sees of `float-math` and `float-bits` with and without the features
//! (`[intro.experimental]`, `[data.basic]`, `[api.float]`, `[api.std.bytes]`).

use emela_driver::{Typecheck, render};

use super::check_files;

/// The diagnostics of `src` as `app/src/main.emel` of a project whose `Pome.toml` is `manifest`.
fn rendered(manifest: &str, src: &str) -> String {
    let mut frontend = Typecheck::default();
    let analysis = check_files(
        &[("app/Pome.toml", manifest), ("app/src/main.emel", src)],
        "app",
        &mut frontend,
    );
    render(&analysis.diagnostics, &analysis.sources, false)
}

const MATH: &str = "[experimental]\nfloat-math = true\n";
const BITS: &str = "[experimental]\nfloat-bits = true\n";
const BOTH: &str = "[experimental]\nfloat-math = true\nfloat-bits = true\n";

/// Without the features, the names of `Float` and `Std.Bytes` are not found.
#[test]
fn without_the_features() {
    insta::assert_snapshot!(rendered(
        "",
        r#"import Float.{PI}
import Std.Bytes

fn main() {
  a = Float.sqrt(4.0)
  b = Float.sin(0.0)
  c = PI
  d = Float.to_bits(1.0)
  e = Bytes.get_f32_le(Bytes.empty(), 0)
  f = Float.pow_int(2.0, 3)
  ()
}
"#
    ));
}

/// With `float-math`, the mathematical names are found and the bit names stay hidden.
#[test]
fn math_without_bits() {
    insta::assert_snapshot!(rendered(
        MATH,
        r#"import Float.{PI}

fn main() {
  a = Float.sqrt(4.0)
  b = Float.atan2(1.0, 1.0)
  c = Float.pow_int(2.0, 3)
  d = PI
  e = Float.to_bits(1.0)
  ()
}
"#
    ));
}

/// With `float-bits`, the bit names are found and the mathematical names stay hidden.
#[test]
fn bits_without_math() {
    insta::assert_snapshot!(rendered(
        BITS,
        r#"import Std.Bytes

fn main() {
  a = Float.to_bits(1.0)
  b = Float.from_f32_bits(0)
  c = Bytes.get_f64_be(Bytes.empty(), 0)
  d = Float.sqrt(4.0)
  ()
}
"#
    ));
}

/// With both features, a program that uses the new names type-checks.
#[test]
fn with_both_features() {
    insta::assert_snapshot!(rendered(
        BOTH,
        r#"import Float.{PI}
import Std.Bytes

fn main() {
  a = Float.sqrt(4.0)
  b = Float.sin(PI)
  c = Float.to_bits(1.0)
  d = Bytes.set_f32_le(Bytes.hex("00000000"), 0, 1.0)
  ()
}
"#
    ));
}
