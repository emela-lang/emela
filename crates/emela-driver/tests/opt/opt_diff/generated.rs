//! Fixed seeds give small, separately reproducible functions. Batch them into one program so
//! [target] costs two builds per target. Check against a model as well: all six runs share Core.

use std::fmt::Write;

use super::{Platform, c_backend, messages, report, run_program};

struct Generator(u32);

impl Generator {
    fn pick(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) % n
    }

    // Grow an Int expression around x and interpret it pointwise on the model's inputs.
    // [fn.operator] [target.number] Keep divisors nonzero here so every seed gets to run.
    fn expression(&mut self, values: &mut [i32]) -> String {
        let inputs = values.to_vec();
        let mut expr = "x".to_owned();
        for _ in 0..2 + self.pick(4) {
            let k = [1, 2, 3, 7, 65537, i32::MAX][self.pick(6) as usize];
            let op = self.pick(5);
            expr = match op {
                0 => format!("({expr} + {k})"),
                1 => format!("({k} - {expr})"),
                2 => format!("({expr} * {k})"),
                3 => format!("({expr} % {k})"),
                _ => format!("(if x < {k} {{ {expr} }} else {{ -x }})"),
            };
            for (v, &x) in values.iter_mut().zip(&inputs) {
                *v = match op {
                    0 => v.wrapping_add(k),
                    1 => k.wrapping_sub(*v),
                    2 => v.wrapping_mul(k),
                    3 => *v % k,
                    _ if x < k => *v,
                    _ => x.wrapping_neg(),
                };
            }
        }
        expr
    }
}

// [api.std.array] [dyn.order] The first map must finish before the second starts.
// Keep both pure pipelines (eligible for fusion) and ones that print every element.
fn pipeline(seed: u32, n: i32, expected: &mut String) -> String {
    let mut rng = Generator(seed);
    let mut values: Vec<_> = (0..n).collect();
    let mut array = "Array.from_list(List.range(0, n))".to_owned();
    for _ in 0..2 + rng.pick(3) {
        let mut body = rng.expression(&mut values);
        if rng.pick(3) == 0 {
            body = format!("dbg({body})");
            for v in &values {
                writeln!(expected, "{v}").unwrap();
            }
        }
        array = format!("Array.map({array}, |x| {body})");
    }
    // Non-commutative so the traversal order matters even without dbg.
    let sum = values
        .iter()
        .fold(0_i32, |s, &v| s.wrapping_mul(3).wrapping_sub(v));
    writeln!(expected, "{sum}").unwrap();
    format!("fn case_{seed}(n: Int) -> Int {{\n  Array.fold({array}, 0, |s, x| s * 3 - x)\n}}\n")
}

/// The generated program gives the model's output on JS with `--no-opt` and by default. Its name
/// ends in `_on_js` so that the run on Bun takes it as well (`tests/opt/mod.rs`).
#[test]
fn generated_programs_agree_across_optimisation_modes_on_js() {
    check_generated(&[Platform::Js]);
}

/// [`generated_programs_agree_across_optimisation_modes_on_js`] on WASM and native C.
#[test]
fn generated_programs_agree_across_optimisation_modes_on_wasm_and_native() {
    check_generated(&[Platform::Wasm, Platform::Native]);
}

fn check_generated(platforms: &[Platform]) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.emel");
    let mut source = String::from("import Std.Array.{Array}\n");
    let mut main = String::from("fn main() {\n");
    let mut expected = String::new();
    for (seed, n) in [
        (7, 0),
        (13, 1),
        (42, 3),
        (89, 4),
        (159, 5),
        (237, 6),
        (354, 7),
        (987, 8),
    ] {
        writeln!(main, "  dbg(case_{seed}(dbg({n})))").unwrap();
        writeln!(expected, "{n}").unwrap();
        source.push_str(&pipeline(seed, n, &mut expected));
    }
    source.push_str(&main);
    source.push_str("  ()\n}\n");
    std::fs::write(&path, &source).unwrap();
    let expected = (0, String::new(), expected);
    let mut failures = Vec::new();
    for &platform in platforms {
        if !platform.available() {
            continue;
        }
        for optimize in [false, true] {
            let mut c = (platform == Platform::Native).then(|| c_backend(optimize));
            let name = format!("{platform:?}, optimize={optimize}");
            match run_program(platform, &path, optimize, "generated", c.as_mut()) {
                Ok(result) if result == expected => {}
                Ok(result) => failures.push(format!("{name}: {result:?}")),
                Err(a) => failures.push(format!("{name}: {:?}", messages(&a))),
            }
        }
    }
    if !failures.is_empty() {
        failures.push(format!("expected {expected:?}\n{source}"));
        report(&failures);
    }
}
