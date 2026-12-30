# `bounds` / `cse` default evaluation

Date: 2026-12-29. Base: `refactor/shared-lir-foundation` = `c2860cfd34a6c13ac5e8329aff71c316391e6c2d`.
Rules under test: `reduce::bounds` (A11/PR-040) and
`reduce::cse` (A12/PR-041) in `crates/emela-core/src/opt/reduce/`, gated by `Rules::bounds` /
`Rules::cse` in `crates/emela-core/src/opt/mod.rs`.

## Question and gate

Both rules are implemented but off in `Rules::default`. Should either turn on by default?

The size gate is the repo convention in `crates/emela-lir/src/opt/mod.rs` ("Feature flags"):
turning a pass on by default requires a reason and approval for a size increase over 2%
(drop specialisation is the precedent: up to 7.5% binary and 3.7% C source growth, no measured
gain, kept opt-in). `docs/optimization.md`
applies the same discipline per artifact (per-program WASM bytes and linked binaries; e.g. the
E1 step 6 measurement reports a median per-item delta and the largest single-item move). Pipeline
order is not at issue: `bounds` already sits after the fusions and before δ, `cse` after folding
and algebra (`crates/emela-core/src/opt/mod.rs` pipeline table); flipping a default changes no
order, and the both-on measurements below are the union of the single-rule effects, so there is
no interaction to account for.

## Method

Four configurations of `Rules::default` (both off, `bounds` only, `cse` only, both on), measured
in-process through the same lowering the tests use, plus real CLI builds:

- **Firing counters** from `Lowered.stats` (`Stats::bounds`, `Stats::cse`) over every
  `crates/emela-codegen-c/tests/programs/*.emel` that lowers as a single file for the `wasm`
  target, the four benchmark programs, and two synthetic trigger programs from the rules' own
  tests. 137 of 209 corpus programs measured; the other 72 need host externals the single-file
  harness does not provide (`print`, `sleep`, …) and are covered by the C corpus below.
- **WASM sizes** (length and FNV-1a hash of the whole component) for the same 137 programs, and
  the `bytes_stable` pins (6 programs + 1 test program + the inline-array feature pin).
- **C source sizes** (length and hash) for all 209 corpus programs through
  `emela-codegen-c`'s `to_c`.
- **CLI artifacts** for the four benchmark projects (`n-body`, `fannkuch-redux`, `binary-trees`,
  `empty`), targets native / wasm / js, per configuration. `n-body` has no wasm build in any
  configuration (missing `sqrt` external; the known failure in `benchmark/run.py`).
  Because the shared `CARGO_TARGET_DIR` lets a parallel track's `emela` binary replace the one
  at the canonical path, each configuration's CLI was copied to a private path (sha256checked,
  all four distinct) before building artifacts; an early both-on JS datum taken through the
  shared path was discarded and re-measured this way.
- **Runtime**, only as supporting evidence: interleaved median-of-7 runs of the n-body JS
  artifact (size 200000), off vs `cse`. The machine was shared with parallel builds throughout,
  so timings are load-contaminated and no verdict rests on them.

## Firing frequency

| Rule | Where it fires (real corpus) | Count |
|---|---|---|
| `bounds` | `option_array` (codegen-c corpus) | 7 |
| `bounds` | benchmarks (`n-body`, `fannkuch-redux`, `binary-trees`) | 0 |
| `cse` | `n-body` (js/c lowering) | 6 |
| `cse` | `array_compose`, `derive_encode_decode`, `field_presence` | 1 each |
| `cse` | `int_show_digits` (non-monomorphic C lowering; 0 in the monomorphic harness) | ≥1 |

Both synthetic trigger programs fire `bounds` once each when on, and the `cse` synthetic does
not fire under the full default pipeline (ζ and folding remove the repetition first), which is
why the corpus counts above are the evidence. `bounds` needs a constant-length array and a
constant-range index, so it is rare by construction. `cse` needs a repeated pure subexpression
in one straight-line `let` chain that survives ζ, folding and algebra.

## Sizes

### WASM

All four configurations produce **byte-identical** WASM for every one of the 137 measured
programs — including the programs where a rule fires (`option_array` under `bounds`; the three
`cse` programs above): length delta 0 bytes, hash unchanged. The 8 `bytes_stable` pins are
likewise unchanged under every configuration, so no pin update is needed for either flip.

### C source (209 programs)

All changes are shrinkages; everything else is byte-identical.

| Config | Program | Before | After | Δ |
|---|---|---|---|---|
| `bounds` | `option_array` | 576,777 | 575,286 | −1,491 (−0.259%) |
| `cse` | `array_compose` | 662,815 | 662,675 | −140 (−0.021%) |
| `cse` | `derive_encode_decode` | 663,615 | 663,581 | −34 (−0.005%) |
| `cse` | `field_presence` | 508,718 | 508,684 | −34 (−0.007%) |
| `cse` | `int_show_digits` | 14,878 | 14,831 | −47 (−0.316%) |

Both-on is exactly the union of the two row sets. The C snapshot tests are unaffected
(`option_array` is not snapshot-pinned; `cargo test -p emela-codegen-c --test snapshots` passes
unchanged, and `option_array` builds and runs under the C run harness with `bounds` on).

### CLI artifacts (benchmarks)

Native and WASM artifacts are byte-identical across all four configurations wherever they
build. The single size change anywhere is JS, and it follows `cse` alone (with or without
`bounds`):

| Problem | Target | off | `bounds` | `cse` | both |
|---|---|---|---|---|---|
| n-body | native | 110,648 | 110,648 | 110,648 | 110,648 |
| n-body | wasm | (no build: `sqrt`) | same | same | same |
| n-body | js | 15,701 | 15,701 | 15,871 (+1.082%) | 15,871 |
| fannkuch-redux | native / wasm / js | 110,520 / 19,265 / 13,277 | identical | identical | identical |
| binary-trees | native / wasm / js | 118,856 / 16,622 / 9,506 | identical | identical | identical |
| empty | native / wasm / js | 95,904 / 13,320 / 5,076 | identical | identical | identical |

### Runtime (supporting only)

n-body JS, size 200000, 7 interleaved rounds each on the shared (contaminated) machine:
off median 0.309 s (min 0.254 s), `cse` median 0.310 s (min 0.250 s); stdout identical. No
difference is measurable. For `bounds` no timing is needed: every benchmark artifact is
byte-identical with it on, so its runtime there is identical by construction, and its one
visible effect (the `option_array` C source) is covered by the C run harness.

## Verdicts

- **`bounds`: flip on.** Maximum growth on any measured artifact is 0.000% (WASM corpus and
  pins byte-identical, native and JS benchmark artifacts byte-identical); where it fires, the
  C source shrinks by 0.259% on `option_array`. The 2% gate is satisfied with no growth at all,
  no correctness regression (see verification below), and the rule removes provably redundant
  tests at the Core IR level rather than relying on downstream passes to absorb them.
  (In the extraction that carries this record, the flip itself was not taken up: 9
  applications and −24 bytes corpus-wide is not an effect worth a default change, so
  `bounds` stays off in `Rules::default` there. The measurement and verdict above stand.)
- **`cse`: leave off.** It would pass the 2% size gate (0.000% on every binary and WASM module;
  +1.082% on the one JS artifact). But its only measurable size effect anywhere is that JS
  growth, its runtime effect is indistinguishable from zero on a contaminated machine, and its
  WASM/native output is byte-identical where it fires — i.e. no demonstrated benefit to carry a
  default change. Revisit if a workload shows a runtime gain on JS or WASM (the targets the
  plan expected it to help), or if the JS growth is investigated and explained.

## Verification (final configuration: `bounds` on, `cse` off)

With `CARGO_TARGET_DIR=/tmp/opencode/ir-shared-target`:

- `cargo test -p emela-core` — pass (384 passed, 1 ignored).
- `cargo test -p emela-codegen-wasm` — pass (195 passed, including `bytes_stable`; no pin
  changed, as measured).
- `cargo test -p emela-codegen-c --test snapshots` — pass (6 passed; no snapshot changed).
- `cargo test -p emela-codegen-c --test run option_array` — pass (the one program whose C
  source changes builds and behaves as on JS).
- `EMELA_OPT_DIFF_FULL=1 cargo test -p emela-driver --test tests opt_diff` — 5 passed,
  1 ignored, 1 failed: `codegen_programs_are_the_same_with_and_without_optimisation` fails
  because `program-option_error_operators` does not build with `--no-opt` (E1109/E2101 on the
  experimental `Result` operators). The failure is in the `--no-opt` build, which runs no Core
  pass at all, and it reproduces identically at the base commit with this change stashed; it is
  pre-existing on `c2860cfd` in this environment and unrelated to either rule.
