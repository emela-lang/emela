# IR optimisation measurement report

Base: `refactor/shared-lir-foundation` at
`c2860cfd34a6c13ac5e8329aff71c316391e6c2d`; every claim below was
re-verified on this base. This report is measurement only: no compiler
behaviour changes are committed. Temporary instrumentation patches used to
collect `Stats`/dump evidence were reverted before committing (each is
described where its numbers appear).

Machine: AMD Ryzen 7 5700X (x86-64), GCC 16.2.1, Node v24.22.3,
wasmtime 49.0.3, debug-profile `emela 0.30.0-dev+c2860cf` built with
`CARGO_TARGET_DIR=/tmp/opencode/ir-shared-target`.

**Load warning.** Several other tracks were building on this machine during
the measurement (load average 20–50 on 16 threads). Wall-clock and
build-time numbers below are therefore *load-contaminated indicative
medians* from interleaved rounds, not quiescent timings. Sizes (bytes),
`Stats`/deopt counters, applied counts and IR/code inspection are
deterministic and unaffected. Precise timings must be re-run on a quiet
machine before any default is flipped on timing grounds alone.

## 1. Workloads and baselines

`benchmark/run.py` on this base has exactly three problems (`n-body`,
`fannkuch-redux`, `binary-trees`) plus `empty`, and two C variants:

- `c`: `-std=c11 -O2 -ffp-contract=off -fno-strict-aliasing -pthread`
  (the same flags `emela build --target native` passes to CC);
- `c-fast`: `-O3 -march=native` (FMA contraction allowed).

There is **no `c-o3-strict` variant in the harness**. For this report it was
added in the (uncommitted) measurement script as
`-O3 -march=native -ffp-contract=off -fno-strict-aliasing -pthread`, so the
`-O3`/CPU effect and the FMA-contract effect are separated.

The other corpora named in the plan exist on this base as follows:

- `crates/emela-codegen-c/tests/programs`: 209 `.emel` programs. Measured:
  WASM and JS build success and artifact bytes for all 209.
- `crates/emela-driver/tests/programs/opt`: 74 `.emel` programs (37
  fused/expanded pairs). Measured the same way.
- "Linear algebra", `effects`, `mixed-app`, red-black tree, `Std.Map`
  insertion: these are measurement programs described in
  `docs/optimization.md` and pass rustdoc, but they are **not committed as
  programs in this repository** (no files match those names). The closest
  committed substitutes are used instead and named as substitutes:
  dense-linear-algebra → `array_compose.emel` + the vector-chain programs in
  `tests/programs/opt/` plus a private dot-product probe (§5);
  `effects` → the codegen corpus effect programs (`effects.emel`,
  `task_*`, `handler_*`); `mixed-app` → no committed equivalent found;
  `Std.Map` → `map_update.emel` and the other corpus programs importing
  `Std.Map`; red-black tree → `Std.Map` is a red-black tree in the standard
  library, so `map_update.emel`'s bulk-insert shape is the substitute.

Every runtime number below is at the maximum harness size
(`n-body` 2,000,000, `fannkuch-redux` 10, `binary-trees` 16), median of 5
interleaved rounds, outputs checked identical across implementations.

## 2. Headline runtime and size numbers (max size)

`vs C` subtracts the empty-program startup of each implementation, as
`run.py` does. All timings load-contaminated (§0); ratios between
implementations measured in the same interleaved rounds are the least
contaminated part.

| workload | impl | median s | vs C | artifact bytes |
|---|---|---:|---:|---:|
| n-body | c | 0.145 | 1.00 | 13,056 |
| n-body | c-o3-strict | 0.128 | 0.88 | 13,056 |
| n-body | c-fast | 0.129 | 0.89 | 13,056 |
| n-body | emela-native | 0.188 | 1.30 | 110,648 |
| n-body | emela-js | 1.635 | 11.04 | 15,701 |
| n-body | js (handwritten) | 0.288 | 1.71 | 2,488 |
| fannkuch-redux | c | 0.206 | 1.00 | 12,880 |
| fannkuch-redux | c-o3-strict | 0.205 | 1.00 | 12,880 |
| fannkuch-redux | c-fast | 0.212 | 1.03 | 12,880 |
| fannkuch-redux | emela-native | 0.408 | 1.99 | 110,520 |
| fannkuch-redux | emela-wasm | 1.080 | 5.24 | 19,265 |
| fannkuch-redux | emela-js | 1.627 | 7.74 | 13,277 |
| fannkuch-redux | js (handwritten) | 0.309 | 1.30 | 906 |
| binary-trees | c | 0.421 | 1.00 | 16,920 |
| binary-trees | c-o3-strict | 0.377 | 0.90 | 21,016 |
| binary-trees | c-fast | 0.419 | 0.99 | 21,016 |
| binary-trees | emela-native | 0.179 | 0.42 | 118,856 |
| binary-trees | emela-wasm | 0.328 | 0.76 | 16,622 |
| binary-trees | emela-js | 0.582 | 1.28 | 9,506 |
| binary-trees | js (handwritten) | 0.343 | 0.72 | 556 |

(`emela-wasm` for n-body does not build: `sqrt` has no
`@external(wasm, …)` host function — the harness's known failure, reproduced
here.)

Separating the C baselines: `-O3` + `-march=native` with the FP contract
off (`c-o3-strict`) buys 0–12% over `c` on these three integer/FP-mixed
workloads; allowing FMA (`c-fast` vs `c-o3-strict`) changes nothing
measurable (0.89 vs 0.88 on n-body, within load noise elsewhere). The
vs-C gap for Emela on fannkuch (2.0× native, 5.2× WASM) and n-body JS
(11×) is therefore not a compiler-flag gap.

Build times (`build s`, one build each, load-contaminated):
emela-native 3.0–6.1 s, emela-js 1.0–2.4 s, emela-wasm 1.1–1.9 s,
handwritten C 0.2–0.3 s. The debug-profile compiler binary dominates the
Emela numbers; treat only the ordering as meaningful.

## 3. Hot loops in the generated code

### fannkuch-redux (`flip`, `shift`)

The generated C `flip` loop (and the JS twin) keeps, per iteration: two
bounds tests with a fresh `em_array_size` call each, an unchecked load
after each test (the `array_get_match` fusion has already removed the
`Some`), and per `Array.set` a runtime uniqueness test
(`em_array_owned_at` in C; a copy-on-write flag in JS) plus a defect check.
There are no `Some`/option allocations in the loop. What remains is
(a) bounds tests whose index is the inward-moving `lo`/`hi` pair — the
existing `bounds` rule cannot prove these (it needs a statically known
length and a constant interval, §7.1), and (b) the per-write ownership
test, which is a runtime decision an interprocedural uniqueness proof
would have to replace.

### n-body (`positions`, `velocities`, `energy`)

The C `positions` loop is the `array_loops` fast form: one bounds/size
test in front of the loop, unchecked inline-aggregate loads
(`em_array_at_agg`, `Body` stored inline in the array in C), then the
checked remainder loop. Per write there is again an
`em_array_owned_at` test. `Body` is an all-scalar 7-field record held by
value in C — the exact shape WASM only gets with `aggregate_arrays` (§7.2).

### binary-trees (`build`, `check`)

One heap allocation per node through the runtime's pooled allocator
(`em_alloc`), no `malloc` per node — which is why Emela-native beats the
handwritten C (0.42×), whose per-node `malloc`/`free` the benchmark README
already calls out. There is nothing bounds/ownership-shaped to remove
here; the remaining cost is allocation + RC drops on tree teardown.

Corpus build totals (deterministic bytes; builds run with 4 workers, timing
not recorded for these): codegen-c WASM 131/209 built (11,192,974 bytes
total, median 38,006; the 78 failures are programs needing host externals
the WASM target does not take — the same skip classes as
`crates/emela-driver/tests/wasm_corpus.rs`), codegen-c JS 206/209
(19,281,160 bytes; the 3 failures use experimental syntax);
`tests/programs/opt` WASM 74/74 and JS 74/74.

## 4. `Stats` and deopt distribution

Method: a temporary, env-gated instrumentation patch printed every Core
rule's `RuleStats` (the merged `Stats` keeps only one aggregate `deopt`
counter), the fusion/elementwise sub-counters, each LIR stage's `Stats`,
and a final Core IR dump per build. The patch was reverted before commit;
the instrumented builds' WASM bytes are identical to the uninstrumented
baseline for all 131 comparable corpus programs. Counts below sum over all
sweeps of the fixed-point pipeline and over the 291 attempted WASM builds
(3 benchmarks + empty, 209 codegen programs, 74 opt programs, 4 probes;
212 produce an artifact, the rest fail at emission after lowering, so
their opt counters still count).
Caveats, which matter for reading the ranking:

- `deopt` counts *sites examined per sweep*, not runtime weight. A rule
  that runs every sweep re-counts the same declined site each sweep.
- Every build includes the full standard library and scheduler copies, so
  the benchmark builds alone contribute ~700 δ deopts and ~100 η deopts
  from shared runtime code (nearly identical across the three benchmarks).
  The ranking is therefore "where the machinery spends its declines", and
  §3/§5 supply the hot-loop weighting.
- Borrow-inference counters (`borrow_functions` etc.) are merged in
  `emela-lir`'s pipeline between stages and were not captured by the
  stage prints; the `0` they show in stage dumps must not be read as
  "borrow inference does nothing".

Core IR, applied / deopt (291 attempted builds):

| rule | applied | deopt | programmes with deopt |
|---|---:|---:|---:|
| δ (`delta`, pre-mono) | 22,917 | **106,950** | 261 |
| δ after mono (`mono-delta`) | 2,155 | **19,286** | 168 |
| η | 49 | **14,846** | 146 |
| ζ | 28,893 | 6,096 | 125 |
| ι | 5 | 4,617 | 135 |
| β | 506 | 2,020 | 112 |
| ζ after mono | 257 | 107 | 2 |
| fusion (all laws) | 969 | 89 | 12 |
| algebra | 120 | 12 | 2 |
| fold (constant) | 3,401 | 6 | 3 |
| unswitch / invariant-vars / split-vars / rebuild | 3 / 3,858 / 14 / 12 | 0 | 0 |

Reading: δ declines dominate because it is the only growing rule and it
examines every direct call every sweep (budget/eligibility rejections,
bundled-function exclusions). η declines 14,846 sites to apply 49 times —
its calling-convention precondition rarely fits. ι applies only 5 times
corpus-wide (its candidates are almost always already resolved by δ/β/ζ
substitution, or deopt on finalizer/`Any`/deep patterns); it is not a
lever on this corpus. The loop transformations never record a deopt (they
report only successes), so their `0` means "uncounted", not "never
declined".

Fusion laws applied (per law, corpus-wide): `bytes_get_match` 410,
`array_get_match` 154, `map_filter` 109, `map_range` 61, `forward` 56,
`array_fold` 42, `array_map` 27, `range_fold` 27, `range_map` 26,
`option_or` 23, `bytes_option_or` 14, `string_concat` 6, `array_filter` 5,
`fold_map` 3, `fold_filter` 2, `map_map`/`filter_map`/`array_map_map`/
`array_fold_map` 1 each. Elementwise group: `flatten` 346, `copy` 241,
`project` 113, `dead` 44, `in_range` 76, `array_compose` 19 (deopt 145).

LIR, applied / deopt (291 attempted builds):

| pass | applied | deopt |
|---|---:|---:|
| reuse (`unpacked` / `reuse` / `rc_deferred`) | 17,310 / 3,483 / 12,130 | — |
| rc cleanup (`rc_pairs` / `rc_borrow_pairs`) | 15,110 / 177 | `rc_borrow_deopts` **26,491** |
| devirt | 240 | 3 |
| closure SRA | 63 | 9,192 |
| tuple SRA | 21 | 0 (deopt counted for records only; records off) |
| record SRA | 0 | 0 |
| `array_loops` (+ fills) | 146 (+82) | 73 |
| switch merged / dce | 9 / 2 | 0 |

Reading: the heap passes do the heavy lifting on this corpus (rc cleanup
and reuse together change ~50k sites). The `rc_borrow_deopts` figure (one
per declined pair) says the borrow-elision half of rc cleanup rarely gets
its uniqueness/liveness proof — but plain pair removal keeps most of the
value. Closure-SRA deopts (9,192 vs 63 applied) are mostly by-design
declines (reference captures, suspending functions, non-direct uses).

## 5. Residual patterns from `after_monomorphization`

Re-verified on this base (`crates/emela-core/src/opt/mod.rs`,
`after_monomorphization`): fusion laws `array_get_match` and `array_map`
once each, then ζ only if they changed something, then δ once, then the
`elementwise` group (which iterates internally up to `MAX_ROUNDS`), then
ceval once. There is no fixed point over the stage, and β, ι, fold,
algebra, η, bounds, cse and the loop transformations do not run there.

What the dumps show:

- The two rerun fusion laws work: in the benchmark/probe dumps there are
  **zero** remaining `match Array.get` sites in final Core IR (loads are
  `ArrayLoadUnchecked` behind a bounds test). Corpus-wide, 23 residual
  `Array.get` matches remain in hot functions, all in
  `array_generic_reads`/`array` shapes the law declines by design
  (unit-typed elements, tuple scrutinees `(get(a,i), get(b,i))`).
- One genuine residual pattern: δ after monomorphisation can copy a
  higher-order wrapper into a loop, leaving a let-bound lambda and an
  indirect call that only β (which does not run after mono-δ) would
  remove. Probe (private, uncommitted): `apply(f,x)=f(x)` called in a
  loop over `at(a,i)`; pre-mono δ deopts it (set parameters), mono-δ
  applies once, and the final dump keeps
  `let f = fn(v) => v*k+1.0 in … (f)(x, provide(;))` inside the loop.
  Corpus-wide, user-code hot functions contain 85 indirect-call sites,
  but almost all take a genuine function *parameter* (higher-order
  combinators), which β cannot remove; the probe shape is the provable
  case. This supports running β/forward after mono-δ
  as a cheap completeness fix, not a measured performance item.
- Bounds tests and `Array.size` reads remain in Core hot functions
  (corpus-wide in loop-containing functions: `bounds_if` 177 sites,
  `Array.size` 247; benchmarks: n-body 5/10, fannkuch 4/6). For native
  C the LIR `array_loops` pass already fronts the provable ones (the
  n-body fast loop of §3) and GCC hoists the inline size load; on JS the
  size read is a runtime call (`$arraySize`) per iteration, twice per
  fannkuch `flip` turn. This is the LICM evidence of §8.
- Probe (dot product): `scaled = Array.map(a, …)` followed by an
  accumulator loop reading `scaled` stays two loops and builds the
  intermediate array (`ArrayMapRange` + separate `Expr::Loop` in the
  dump). This is the elementwise "Not done: a loop with an accumulator
  as the reader" case, reproduced directly.

## 6. `Type::Any` on hot paths

Origins on this base (all deliberate, all at boundaries):

- Exported generic roots instantiated at `Any`
  (`crates/emela-core/src/mono.rs`, `uniform_args`).
- Task-group boundaries in `crates/emela-core/src/lower/fiber.rs`:
  the `start[A]` wrapper's return and the task function's result are
  `TypeId::ANY` (lines 664, 791, 863), the cause type of a background
  handler falls back to `ANY` (713–714), and a discarded fork result is
  bound at `ANY` (779).
- Generic builtin handler operations: a handler's implementation of a
  generic operation sees its type parameters as `Any` (documented on
  `Type::Any` in `crates/emela-core/src/ir.rs`); the scheduler's `fork`
  is the concrete instance in the dumps (`fork[any, {}]`,
  `fn() -> any`).

Measurement (final Core dumps of the 291 attempted builds, 4,702
loop-containing functions; searched with `count_any.py` (§9), which
counts type-token `any` occurrences per function chunk — a function is
hot when its chunk contains `loop(` or `recur(`, and the identifier
`List.any` is excluded): **in the dumps searched, no user hot loop body
contains `Any`**.
The only two hot functions containing `Any` tokens are
`suspending_fold`/`suspending_map` in `range_fold_map`, and there the
`Any` sits in the nested `Tasks` handler lambda (executed once per
`start`), not in their loops. The three benchmark dumps contain zero
`Any` anywhere in user code. Total `Any` tokens corpus-wide: 378, almost
all in duplicated scheduler/runtime copies.

**Verdict: the gate for `Any` tracking is not triggered.** In
the dumps searched there is no evidence of `Any` leaking onto hot
paths; the boundary uses are cold (per task start / per export call)
and their cost is a word-sized
boxed channel that the runtime already pays by design.

## 7. Follow-up probes

Each probe is a temporary patch on this base, reverted before commit,
measured over the same WASM corpus plus the benchmarks (size comparisons
cover the 212 programmes that build on WASM).
Sizes are exact; runtime is load-contaminated and labelled.

### 7.1 `bounds` / `cse` default-on

`Rules::default` has both off (`bounds: false, cse: false`).

| rule | applied (291 attempted builds) | where |
|---|---:|---|
| `bounds` | 9 | `option_array` (7), `opt/option_expanded` (2) |
| `cse` | 14 | `bench-n-body` (6), `split_vars` pair (2+2), 4 single sites |

WASM size effect: 2 of 212 programmes change, −12 bytes each (−0.01%);
total −24 bytes on 12,982,806. No programme grows. (The `bounds` rule's
preconditions — statically known length from a literal list or constant
`ArrayMapRange`, constant index interval — are why fannkuch's
variable-index tests and the benchmarks' loops are untouched; the LIR
`array_loops` pass and the C compiler already absorb the provable cases.)

### 7.2 WASM `aggregate_arrays` default-on

`WasmOptions::default` has it off. Turning it on: 12 of 212 programmes
change, **all grow** (+37…+420 bytes; largest +1.40% in
`opt/array_sort_by_fused`, most under +0.2%); corpus total
12,982,806 → 12,985,377 bytes (+2,571, +0.02%). Every programme is inside
the plan's 2% size gate. Benchmark WASM sizes are unchanged (fannkuch and
binary-trees have no all-scalar record/tuple array elements; n-body does
not build on WASM).

Runtime probe (private): an array of 100,000 4-×`Float` records, mapped
and summed per repetition, WASM via wasmtime, CPU time (rusage), 9
interleaved rounds at 50 repetitions: aggregate_arrays **off median
0.157 s, on median 0.175 s** — every "on" sample above every "off" sample
(≈11% slower on). Caveat: the probe reads elements through a
`match Array.get` helper, whose `Option` payload boxes the element
anyway, so it may not be the shape the feature helps (construction via
`ArrayMapRange` is the other half); and the machine was loaded. The
allocation saving is real by construction (no per-element box), but on
this evidence the layout change does not pay at run time.

### 7.3 `ParameterEscape` connection probe

`escape.rs` documents that the interprocedural `ParameterEscape` summary
exists but SRA does not consume it (`escaping()` seeds every parameter as
escaping; closure SRA does not consult escape at all on this base — the
claim that it calls the intraprocedural version is outdated).
Probe: SRA's tuple planning switched to a summary-based escape set
(`Seed::FromBody` + `Calls::Summaries`), summary verified `Known` at run
time. Result over the same corpus: `sra_tuples` 21 → 21, every LIR applied
counter identical, **0 programmes change by a single byte**. The summary
buys nothing on this corpus because tuple candidates are rejected by
use-shape conditions (`other` uses, field reads, tag switches) or are
already non-escaping; parameter-derived tuples that escape do so through
their uses, which the summary does not change.

## 8. Go / No-Go per item

### Short-term items

| item | verdict | evidence |
|---|---|---|
| `bounds`/`cse` default-on | **No-Go as an optimisation; safe to flip opportunistically** | §7.1: 9 + 14 applications corpus-wide, −24 bytes total, no growth. Nothing measurable to gain; do not spend the milestone expecting a runtime effect. |
| WASM `aggregate_arrays` default-on | **No-Go now** | §7.2: size gate passes (+0.02% total, max +1.4%) but the one record-array runtime probe is ≈11% slower in CPU time. Revisit only with a quiescent re-measure on a construction-heavy probe (and ideally a wasmtime-version check). Keeping it opt-in costs nothing. |
| let-bound scrutinee fusion / β-forward after mono-δ | **Go (small)** | §5: probe_mono leaves a let-lambda + indirect call in a loop after mono-δ; corpus user-code cases are rare (85 hot indirect sites, mostly genuine parameters), so treat as completeness, not performance. |
| `algebra` basic laws | **Defer (insufficient evidence)** | Corpus-wide `x * 1` residuals: 45 in dumps (mostly runtime copies); `x + 0`: 0 with the dump pattern searched. No hot-loop site identified in the benchmarks. Revisit if a residual census on user code shows sites. |
| doc inconsistencies | **Go (0.5 d, confirmed on this base)** | `opt/mod.rs:151` still describes the pre-D3 `Laws::default` (actual: all implemented laws); `crates/emela-driver/src/backend/c.rs` `lir_options` doc says reuse does not run by default (it does); `ownership.rs` Consumer section says reuse reads its facts (reuse.rs makes its own one-use proof + runtime test and never calls `unique_after`). |

### Analysis items reserved for later

| item | verdict | evidence |
|---|---|---|
| `sizes` order tracking + `Loop` counter | **Go** | `sizes.rs` "Not done" re-verified (equalities + `ArrayMapRange` only). In-loop bounds tests remain on hot paths the equality facts cannot discharge (fannkuch `lo`/`hi` vs size; dot-probe `i < size(a)` where `a` is a `map_range` result read by an `Expr::Loop`). `in_range` applied only 76 times corpus-wide. This is the blocker for both items below. |
| accumulator-as-reader `array_compose` | **Go** | Reproduced directly (dot probe, §5): producer loop + accumulator reader loop + a built intermediate array. Expected gain is unmeasured quiescent; the probe is the before/after rig. |
| `array_pipeline` law | **No-Go / defer** | No committed workload shows the `filter`+`map`→`Array.from_list` shape hot (`array_filter` applied 5 times, `filter_map` 1). The design-verification day is only justified when such a workload appears; the new-builtin wiring cost is not. |

### Larger items

| item | verdict | evidence |
|---|---|---|
| Connect `ParameterEscape` to SRA | **No-Go / defer** | §7.3: engaged probe, zero delta (21→21 tuples, 0 bytes). Revisit only alongside record-SRA work that creates demand. |
| Reference-field / closure SRA expansion | **No-Go** | Record SRA applies 0 times corpus-wide (and is off); closure SRA already runs (63 applied). Its 9,192 deopts are by-design shape declines, not escape-precision losses (§4, §7.3). |
| Interprocedural uniqueness / static unique `Unpack` | **Go, scoped and measured** | The runtime tests are on hot paths today: `em_unique` branch per `Unpack` in C emission, `em_array_owned_at` per write in fannkuch `flip` (2/turn) and n-body's `positions` loop. Ownership analysis is intraprocedural (parameters `Unknown`). The fannkuch 2× native gap is the motivating workload. Scope the first step to proving loop-carried array ownership in `array_loops` fast loops and `Unpack` sites; require a quiescent A/B before any default change. |
| Stack/arena allocation for non-escaping aggregates | **No-Go / defer** | Tuple SRA fires only 21 times corpus-wide; everything else either escapes by design (binary-trees nodes) or is already by-value (C/WASM records). No allocation-hot leftover was found in the benchmark C output. |
| `Any` origin tracking | **No-Go (gate not triggered)** | §6: zero `Any` in user hot loop bodies across all dumps. |

### Reserved items: promotion?

| item | verdict | evidence |
|---|---|---|
| C-specific (`-O3`/`-march=native` default, LTO, `em_str_eq` inline) | **Do not promote** | §2: `c-o3-strict` gains ≤12% (n-body only, 0% fannkuch); FMA adds nothing measurable. `em_str_eq` is indeed the non-inline runtime entry (declared in `emela_runtime.h:358`, one of few non-inline hot candidates among 38 `static inline`s), but no benchmark is string-compare-hot, so there is no workload evidence to spend on it ahead of the LLVM decision. |
| Core LICM (general) | **Do not promote generally; promote a scoped `Array.size` hoist evaluation for JS/WASM only** | `Array.size` reads remain in Core hot loops (247 corpus-wide; JS emits a runtime call per iteration, §5). On C the compiler already hoists the inline load. A narrow, defect-free hoist (size/index arithmetic only) for targets without a strength-reducing backend is justified; general LICM still collides with defect-order accounting and the native backends already do it. |
| Induction variables | **Do not promote** | The benchmark counters (`lo`/`hi`, `i`) are already simple increments in the emitted C/JS/WASM; no residual affine-counter pattern was found in the dumps. |

## 9. Reproduction

The measurement scripts are committed under `benchmark/ir-measurement/`
(`measure.py`, `collect_stats.py`, `aggregate_stats.py`, `count_any.py`,
`count_residual.py`, probes in `benchmark/ir-measurement/probes/`).
The deterministic parts reproduce with:

```console
cargo build --bin emela
IR_MEASURE_WT=$PWD python3 benchmark/ir-measurement/measure.py builds     # sizes + build s (load-contaminated)
IR_MEASURE_WT=$PWD python3 benchmark/ir-measurement/measure.py runtime    # 5 interleaved rounds, max sizes
IR_MEASURE_WT=$PWD python3 benchmark/ir-measurement/measure.py corpus     # 209 + 74 programmes, wasm/js sizes
```

Stats/dump numbers additionally need the temporary instrumentation
described in §4 (reverted; re-apply by printing `RuleStats` in
`run_with`/`after_monomorphization`, stage `Stats` in
`emela-lir/src/opt/mod.rs`, and the final module in `lower_with`), then:

```console
IR_MEASURE_WT=$PWD python3 benchmark/ir-measurement/collect_stats.py baseline wasm 8
python3 benchmark/ir-measurement/aggregate_stats.py ir-measurement-results/stats-baseline-wasm.json
python3 benchmark/ir-measurement/count_any.py ir-measurement-results/dumps/*.core.txt
```

Two hazards found during measurement, for whoever re-runs this: (1) the
shared cargo target dir binary can be overwritten by parallel builds —
copy the built binary to a private path before running a collection, and
audit that every programme emitted `IRMEASURE` lines (one run lost 91/288
programmes this way and was discarded and re-run); (2) `benchmark/run.py`
writes into the worktree's `benchmark/results/` — the measurement script
writes to its own results directory instead, so the tree stays clean.

Suggested follow-ups (not started): quiescent re-run of §2 and §7.2;
the doc fixes listed in §8.

## Addendum (2026-12-29): §7.2 re-measured, knock-on default reverted

The quiescent re-run of §7.2 requested above was done in
`docs/ir-optimization-wasmagg-ab.md` (interleaved CPU-time
rounds, wasmtime fuel and peak pages): the record-array probe regresses
+8–11% in CPU time and +16% in fuel with `aggregate_arrays` on, confirming
§7.2's direction and magnitude; a `map_range` build+fold shape regresses
+25–28% in CPU time. The `aggregate_arrays` default flip was therefore
reverted to off (opt-in) before merging. This addendum does not change any
conclusion above; §7.2's No-Go stands as written.

## Addendum (2026-12-29): §5 and §7.1, later outcome

Two items above were later implemented. §5's recommendation (run β after mono-δ) is in
`after_monomorphization` in `crates/emela-core/src/opt/mod.rs`: β
applies the let-bound lambdas δ copied in, before the forwarding and
fusion laws run again on what δ and β exposed. §7.1's defaults were
settled by the measurement in `docs/ir-optimization-bounds-cse.md`:
neither default was changed — `bounds` measured 9 applications and −24 bytes
corpus-wide, so flipping it was not taken up, and `cse` was left off
(no demonstrated benefit; see the `cse` field in
`crates/emela-core/src/opt/mod.rs`). This addendum does not change any
conclusion above; §5's Go (small) and §7.1's evidence stand as
written.
