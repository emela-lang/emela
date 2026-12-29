# WASM `aggregate_arrays` default A/B: quiescent re-measure and decision

Base: `refactor/shared-lir-foundation` at
`c2860cfd34a6c13ac5e8329aff71c316391e6c2d`.
Date: 2026-12-29. Question: an earlier evaluation flipped
`WasmOptions::aggregate_arrays` to on by default (rationale in
`docs/ir-optimization-wasm-aggregate.md`: sizes within the 2% gate, large
peak-memory gains for distinct elements, wall-clock inconclusive under
load), while the measurement report (`docs/ir-optimization-measurement.md` §7.2) ruled
No-Go: its record-array probe was ≈11% slower in CPU time with 9/9 separated samples
under load and "needs quiescent re-measure". This record is that re-measure
and the keep-or-revert decision it forces.

**Verdict: REVERT.** `aggregate_arrays` is off by default again (opt-in; the option
and both representations are unchanged). Reasoning is at the end; the split table
comes first because the effect is shape-dependent and the option is global.

## Method

- Two private compiler binaries from the same base, differing only in the default:
  `emela-on` (HEAD as integrated, `aggregate_arrays: true`) and `emela-off` (same tree
  with the default flipped back to `false` for the scratch build, then restored).
  Each was copied out of the shared target dir immediately after building and
  sha256-verified before every measurement session (`on` =
  `7d74cf13f115463320ad1…`, `off` = `50993b9ebc793d50…`; the harness asserts both
  hashes at session start). Debug profile, as in the earlier measurement — the emitted WASM does not
  depend on the compiler profile; outputs were checked byte-for-byte identical
  between sides for every workload (stdout/stderr compared).
- CPU time is the child rusage (user+sys) delta around each wasmtime run, which
  excludes scheduling delay, so it stays meaningful under load in a way wall time
  does not. Rounds are interleaved AB/BA (9 rounds per workload per session);
  medians, ranges and full separation are reported. Two sessions were run
  (machine conditions below).
- Fuel is the least wasmtime `-W fuel` at which the build completes with correct
  output (binary search, tolerance 0.05% or 1,000 fuel), and peak memory is the
  least `max-memory-size` in 64 KiB pages at which it completes with correct output
  (`-W trap-on-grow-failure=n`). Both are deterministic and load-independent.
  wasmtime 49.0.3, the version the earlier measurements used.
- Workloads: the earlier record-array probe (`probe_records.emel`, unchanged: 100,000
  4×`Float` records, `Array.map` construction plus `match Array.get` reads per
  repetition, 50 repetitions as in the earlier measurement); reconstructions of the earlier
  synthetics (their sources were not retained — see the replication check below);
  the seven corpus programs with a qualifying shape from
  `docs/ir-optimization-wasm-aggregate.md`; and the benchmark programs that build
  for WASM.
- Machine: AMD Ryzen 7 5700X (16 threads), same machine as the earlier measurement. It is never
  fully idle (VRChat ≈3 cores and the desktop run throughout). Session 1 ran in a
  clean window (loadavg ≈7–8/16, wall ≈ CPU within 1–2% — the single-threaded runs
  were not contended). Session 2 ran while another track's `cargo test` was using
  the machine (loadavg 7→17, wall ≈1.5–2× CPU; absolute CPU medians inflated
  20–50% on both sides, ratios and separation preserved). The corpus-CPU check ran
  under heavier load (loadavg ≈32) and is reported only to show its noise floor.

Replication check for the reconstructed synthetics: fuel and peak reproduce the
earlier measurement almost exactly at this base — `map_range` build+fold fuel
424.6M→508.8M (ratio 1.198; earlier: 415M→499M, 1.202), `Array.repeat` per
repetition 810.3M→552.3M
(earlier: 810M→553M), read-only distinct 428.1M→421.8M (0.985; earlier: 0.986),
from-list 846.3M→781.8M (0.924; earlier: 0.923), and every peak row below matches
the earlier page counts exactly. The reconstructions are therefore the same shapes
the earlier measurement used, with two noted deviations: the from-list program builds its list
with an iterative loop instead of recursion (50,000-deep recursion exhausts the
WASM stack), and the set-fill program's read path differs from the earlier synthetic
(see scrutiny points).

## Headline A/B (on ÷ off; CPU = median of 9 interleaved rounds)

| Workload (shape) | CPU s1 | CPU s2 | Fuel on/off | Peak pages off → on |
|---|---:|---:|---:|---:|
| Earlier record-array probe: `Array.map` build + `match get` reads ×50 | 1.082 | 1.109 | 1.160 (1650M→1913.5M) | 171 → 98 |
| `map_range` build + `Option.or` fold, per rep (50k ×30) | 1.281 | 1.250 | 1.198 (424.6M→508.8M) | 31 → 13 |
| Read-only distinct (200k built once, folded ×30) | 0.960 | 0.930 | 0.985 (428.1M→421.8M) | 123 → 49 |
| `Array.repeat` built once, folded ×30 (200k) | 1.029 | 1.025 | 0.963 (386.6M→372.3M) | 25 → 49 |
| `Array.repeat` built per rep + fold (200k ×30) | 1.338 | 1.253 | 0.682 (810.3M→552.3M) | 25 → 49 |
| Set-fill loop + fold per rep (100k ×20) | 1.043 | 1.137 | 0.931 (838.3M→780.3M) | not measured |
| From-list (loop-built list) per rep + fold (50k ×30) | 0.953 | 0.966 | 0.924 (846.3M→781.8M) | not measured |

CPU medians (ms, off → on): session 1 — record-array probe 114.8→124.1, map_range
97.2→124.5 (120 reps), read-only 100.7→96.7 (120 reps), repeat-once 91.7→94.4
(120 reps), repeat-per-rep 92.6→123.9 (60 reps), set-fill 115.8→120.8 (40 reps),
from-list 133.7→127.3 (30 reps). Session 2 — 158.4→175.5, 148.7→185.9,
110.2→102.5, 96.4→98.8, 124.7→156.2, 163.7→186.0, 156.2→150.9 at the same
repetition counts. Separation: session 1 separates 9/9 on every workload except
read-only (ranges overlap early, then drift apart); session 2 separates 9/9 on
every workload except from-list (noisy under load). The sign of every CPU ratio
agrees across sessions.

Reading the split:

- Construction shapes regress in both currencies. The record-array probe and the
  `map_range` build+fold (the canonical `Array.from_list(List.range(…).map(…))`
  / `Array.map` idiom) are +8–11% and +25–28% in CPU time and +16% and +20% in
  fuel with the option on. This quantifies the earlier accepted trade-off (2): the
  `map_range` loop boxes the closure's leaves, copies them into the element
  slots and drops the box (`crates/emela-codegen-wasm/src/emit/values.rs`), one
  allocation+copy+free per element. The earlier ≈11% CPU figure is confirmed
  (session 2: +10.9%, separated 9/9; session 1 in the clean window: +8.2%).
- Read-mostly distinct shapes win modestly in time and largely in memory:
  read-only fuel 0.985, CPU 0.93–0.96, peak 123→49 pages; from-list fuel 0.924,
  CPU 0.95–0.97.
- `Array.repeat` is the counter-shape in both dimensions that matter. Peak
  doubles (25→49 pages, the earlier trade-off (1), reproduced exactly: a boxed
  repeat shares one box, an inline repeat stores two slots per copy). Worse, the
  fuel win does not reach CPU time: built per repetition it executes 0.68× the
  fuel but takes 1.25–1.34× the CPU time (separated 9/9 both sessions). Fuel
  counts instructions, so bulk fill/copy work is charged far below its memory
  traffic; the earlier fuel row for this shape must not be read as a time gain.
  This also matches the earlier measurement's own first wall-clock session (repeat+fold
  43.9→64.6 ms), which was discounted as contaminated at the time.
- Set-fill (my reconstruction) splits the same way: fuel 0.931, CPU 1.04–1.14.

## Corpus and benchmarks

The seven qualifying-shape corpus programs (fuel = least fuel to completion;
sizes are the emitted components):

| Program | Fuel on/off | Size off → on |
|---|---:|---:|
| `array_compose` | 1.0003 | 177,594 → 177,902 (+0.17%) |
| `array_effects` | 1.0087 | 197,826 → 198,051 (+0.11%) |
| `array_generic_reads` | 0.9965 | 46,038 → 46,359 (+0.70%) |
| `array_loops_fills` | 1.0006 | 149,373 → 149,450 (+0.05%) |
| `array_loops_writes` | 0.9996 | 201,448 → 201,691 (+0.12%) |
| `array_repeat` | 1.0024 | 35,991 → 36,411 (+1.17%) |
| `option_array` | 1.0000 (byte-identical) | 163,085 → 163,085 (0%) |

Totals: fuel 53,892,575 → 53,893,552 (+0.002%), size 971,355 → 972,949 (+0.16%).
Per-invocation CPU time on these programs is startup-dominated (wasmtime startup
alone is ≈9–10 ms of their 10–20 ms totals; the byte-identical `empty` benchmark
control itself measures a 1.045 median ratio between identical binaries), so it
cannot resolve effects under 2% and is not used as evidence; fuel is the corpus
discriminator and it is neutral. Note these programs exercise qualifying shapes
only trivially (a handful of elements), so corpus neutrality says nothing about
the synthetic shapes above — it only says the flip neither helps nor hurts the
existing programs' executed instructions.

Benchmarks: `fannkuch-redux`, `binary-trees` and `empty` are byte-identical on
and off; `n-body` does not build for WASM in either form (`sqrt` has no
`@external(wasm, …)` host function, the known failure). Byte pins in
`crates/emela-codegen-wasm/tests/module/bytes_stable.rs` do not move in either
direction (verified by the test suite after the revert; the inline-array pin sets
the option explicitly).

## Decision rule and verdict

Rule (set before measuring): revert if quiescent CPU time regresses consistently
by more than 2% on the record-array probe / qualifying-shape corpus without
offsetting fuel or peak-memory gains on the same shapes; keep if the regression
is under 2% or fuel/memory gains dominate on combined construct+read workloads;
if the split is by shape, weigh it explicitly (the option is global, there is no
per-shape switch).

Application:

1. The primary trigger is met on the record-array probe: CPU +8.2% (clean
   window, separated 9/9) and +10.9% (loaded, separated 9/9) — consistent, well
   over 2% — and fuel on the same shape regresses +16.0%, so there is no fuel
   offset. The combined construct+read workload regresses further (+25–28% CPU,
   +20% fuel). This is the exact evidence the measurement report asked for ("revisit only with
   a quiescent re-measure on a construction-heavy probe"), and it confirms
   the earlier report rather than overturning it.
2. The peak-memory gain on distinct shapes is real and was weighed, not ignored
   (record-array probe 171→98 pages, read-only 123→49, map_range 31→13). It does not
   dominate, for three reasons. (a) It is bought with a 25–28% CPU regression on
   the dominant construction idiom, paid on every `Array.map` / mapped-range
   build, while the time gains on the winning shapes are small (read-only fuel
   −1.5%). (b) It reverses sign within the same element family: a repeated
   value (fill/repeat — grids and initialized buffers) doubles peak memory and
   regresses CPU time by 25–34% despite its fuel "gain", and which of the two
   cases a given array is in is data-dependent, not knowable when the default
   is chosen. (c) On the actual corpus the flip buys nothing measurable
   (fuel +0.002% in aggregate) for +0.16% size.
3. The cost of reverting is low: the representation remains available opt-in
   through `WasmOptions.aggregate_arrays`, and the emitter improvement the earlier evaluation
   identified (store the `map_range` closure's leaves directly into the element
   slots instead of box-copy-drop; still absent at this base) is the right
   precondition for re-flipping, followed by this same A/B.

**Verdict: REVERT.** `WasmOptions::default` sets `aggregate_arrays: false`;
`docs/optimization.md` records the revert in the inline-array-elements
section, and
`docs/ir-optimization-wasm-aggregate.md` carries a superseded banner.
`docs/ir-optimization-measurement.md` gains a dated addendum only; its §7.2 No-Go
stands as written.

## Reviewer scrutiny points

- Session 2 ran under another track's test load. Its absolute CPU medians are
  inflated and its from-list samples do not separate; it is used only as a
  sign-consistency check. Session 1 (clean window, wall ≈ CPU) and the
  deterministic fuel/peak rows carry the verdict. A third session on a fully
  idle machine would tighten the CPU magnitudes, not the signs.
- Fuel undercounts bulk memory work (repeat-per-rep: fuel 0.68×, CPU 1.25–1.34×).
  Any future flip argued from fuel alone should be required to show CPU time on
  the fill/repeat shapes too.
- Set-fill peak was not measured, and my set-fill reconstruction differs from
  the earlier synthetic (earlier fuel 1.073; mine 0.931 — mine builds a zero array
  with `Array.repeat` per repetition and reads via `Option.or`). Its CPU
  regression (+4–14%) agrees in direction with the other construction shapes;
  do not quote its fuel ratio against the earlier one.
- From-list peak was not measured; by analogy with read-only distinct it should
  favour inline, but that is inference, not measurement.
- Corpus CPU ratios (0.97–1.00, loadavg ≈32) are reported in the harness logs
  only as a noise-floor demonstration (empty control: 1.045 between identical
  binaries). They are not evidence for either side.
- The synthetics are reconstructions (the earlier sources were not retained). The exact peak-row
  and near-exact fuel-row replication above is the argument that they are the
  same shapes; the two deviations (loop-built list, set-fill read path) are
  named where they occur.
- Both binaries are debug-profile builds from a shared target dir used by other
  tracks; private-copy sha256 verification before each session (asserted in the
  harness) is what makes the A/B trustworthy despite that.

## Reproduction

Private binaries and harness (uncommitted, under `/tmp/opencode/wasmagg-ab/`):
`measure.py` asserts both sha256 hashes, then

```console
python3 measure.py cpu records=50,maprange=120,readonly200k=120,repeatonce=120,repeatbuild=60,setfill=40,fromlistrec=30 9
python3 measure.py fuel maprange readonly200k repeatonce repeatbuild setfill fromlistrec records
python3 measure.py fuel array_compose array_effects array_generic_reads array_loops_fills array_loops_writes array_repeat option_array
python3 measure.py peak readonly200k repeatonce repeatbuild maprange records
```

To rebuild the pair from this base: build `emela` from the tree as-is (on), copy
the binary aside; set `aggregate_arrays: false` in `WasmOptions::default`, build
again (off), copy aside, restore the tree. Build each synthetic with both
binaries (`emela build --target wasm`) and run under
`wasmtime run -S p3=y main.wasm <reps>`. Raw session logs are in
`/tmp/opencode/wasmagg-ab/results/` (`cpu-session1.txt`,
`cpu-synth-session1.txt`, `cpu-all-session2.txt`, `fuel-synth.txt`,
`fuel-corpus.txt`, `peak.txt`).
