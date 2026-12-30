# WASM `aggregate_arrays`: evaluation and default decision

> **Superseded (2026-12-29).** The default flip decided below was reverted:
> `WasmOptions::aggregate_arrays` is off by default again (opt-in). The quiescent A/B
> re-measure demanded by the measurement report (`docs/ir-optimization-measurement.md` §7.2) confirmed the
> record-array probe's CPU-time regression (+8–11%, fuel +16%) and a +25–28% CPU regression
> on `map_range` construction, with the peak-memory gain for distinct elements reversing
> for repeated values. The measurements below are unchanged history; the decision and its
> trade-off acceptance are superseded by `docs/ir-optimization-wasmagg-ab.md`.

Base: `refactor/shared-lir-foundation` at `c2860cfd` (the shared-LIR refactor: the C and WASM
backends share the `Values` analysis and `ArrayElementForm` from `emela-lir`).
This record was the measurement behind flipping `WasmOptions::aggregate_arrays`
on by default; the flip was later reverted (see the superseded banner above).

## How the option reaches code generation

- `emela-driver`'s `CoreWasm` holds `WasmOptions::default()` and passes it to
  `compile_with_wasm_options` (`crates/emela-driver/src/backend/wasm.rs`,
  `crates/emela-codegen-wasm/src/lib.rs`). No command-line flag sets it.
- The emitter's single gate is `Builder::inline_array_elem`
  (`crates/emela-codegen-wasm/src/emit/statics.rs`): with `aggregate_arrays` off it returns
  `None` and every array keeps one word per element. With it on, the answer comes from the
  shared `emela_lir::ArrayElementForm::of_array`, which wraps
  `emela_lir::analysis::values::all_scalar`.
- `all_scalar` accepts a non-empty tuple or a single-variant, non-error, non-external record
  whose fields are scalar leaves (`Int`/`Bool`/… `i32`, `Int64` `i64`, `Float` `f64`, and a
  nullary enum's tag as `i32`) or nested aggregates of scalar leaves, expanded in place. A
  field whose representation is a reference rejects the whole type: `String`, `Bytes`, `List`,
  `Array`, `Cell`, a function, `Any`, and any record/tuple containing one of those therefore
  stays boxed. (There is no per-field drop map for an inline element; an element with a
  reference field cannot be stored inline.) An error enum is rejected as well, so a type that
  must be told apart by pointer never inlines.
- One further gate applies only to a *nested* element (a record/tuple field that is itself an
  aggregate): `inline_array_elem` also requires `Values::index(elem)` to be `Some`, i.e. the
  shared by-value analysis with the WASM options must hold the element type by value. A type
  the module uses in a way that analysis cannot convert — a `Cell` subtree, a root/export/
  external/const/error-show signature, a multi-leaf result crossing the one-word suspend or
  fiber channel, a polymorphic operation's type parameters — keeps a nested element boxed
  even with `aggregate_arrays` on. A flat all-scalar element inlines regardless of those
  exclusions, because its slots are copied as bytes and no leaf is ever a reference.
- When inline, the array descriptor gets `refs[0] = false` and stride `slots` (one 8-byte slot
  per leaf), the same contract the C runtime uses (`EM_KIND_ARRAY`, `value_size = 8 * slots`
  for the box a read may still make). Construction (`array_from_list_agg`, `array_fill_agg`,
  the `ArrayMapRange` loop), `Array.set` (`array_set_agg`), `slice`, `concat` and `copy` copy
  element slots and retain no per-element box. Two reads still box one element, in both
  forms: `Array.get` (its `Option` payload is one reference) and `Array.to_list` (a list head
  is a reference). `ArrayGetOr`/`ArrayLoadUnchecked` into a by-value destination load the
  leaves straight from the array with no box and no `dup`.

## Method

Each program was compiled twice with `values` on (the E1 default) and only
`aggregate_arrays` toggled, through a temporary harness that lowers like the test support
code and uses the same `Std.Console`/`Std.Clock` host substitution as
`crates/emela-driver/tests/wasm_corpus.rs` for the C corpus programs. The harness was not
committed; the numbers below are reproducible by toggling the option in any such harness.

Size is the emitted component's byte length. Peak memory is the least wasmtime
`max-memory-size` (in 64 KiB pages) at which the build completes, with
`trap-on-grow-failure=n`; it is deterministic. Executed work is the least wasmtime `-W fuel`
at which the build completes (±1M fuel), also deterministic. Wall-clock timings were taken
with interleaved off/on pairs on a machine shared with other builds; they are reported at
the end, labelled contaminated, and no conclusion rests on them.

## Code size

Corpus `crates/emela-codegen-c/tests/programs`: 209 programs, 203 build for WASM (five fail
in both forms on their own external functions and one, `const_self_release`, is in
`wasm_corpus`'s skip list for printing in a const). Seven programs change; the other 196 are
byte-identical.

| Program | Element shape | Boxed | Inline | Δ |
|---|---|---:|---:|---:|
| `array_compose` | `Array[Dual]`, `Dual(Float, Float)`, via generic `Vector[T]` | 192210 | 192740 | +0.276% |
| `array_effects` | `Array[Vec3]`, `Vec3(Float, Float, Float)` | 199511 | 199892 | +0.191% |
| `array_generic_reads` | `Array[Vec3]` via generic `Array[A]` reads; its `Array[Named]` (`String` field) stays boxed | 48972 | 49437 | +0.950% |
| `array_loops_fills` | `Array[Point]`, `Point(Float, Float)`, from `from_list(map(range))` | 149217 | 149294 | +0.052% |
| `array_loops_writes` | `Array[Point]` in `moved` | 156066 | 156301 | +0.151% |
| `array_repeat` | `Array[Point]` via generic `Array.repeat` | 35756 | 36179 | +1.183% |
| `option_array` | `Array[Point]`, `Point(Int, Int)`, through the `ArrayGetOr` fusions | 168758 | 168949 | +0.113% |

Totals over the 203 built programs: 19,198,584 → 19,200,886 bytes (+2,302, +0.0120%). The
largest single growth, `array_repeat` at +1.183%, is inside the rule stated in
`crates/emela-lir/src/opt/mod.rs`: a reason and approval are required for a size increase
over 2% when turning a pass on by default; no program here reaches 2%.

Benchmarks (`benchmark/problems/*/emela/src/main.emel`, compiled at the codegen level):

| Program | Boxed | Inline | Δ |
|---|---:|---:|---:|
| `empty` | 13320 | 13320 | 0% |
| `n-body` (`Array[Body]`, six `Float`s) | 156578 | 156489 | −0.057% |
| `fannkuch-redux` | 144657 | 144657 | 0% |
| `binary-trees` | 142070 | 142070 | 0% |

Synthetic programs chosen for the shapes the corpus lacks:

| Program | Shape | Boxed | Inline | Δ |
|---|---|---:|---:|---:|
| point array | `Array[Point(Int, Int)]`, 10k distinct | 14602 | 14654 | +0.356% |
| point loop | `Array[Point(Int, Float)]` folded with `Option.or` | 21602 | 21622 | +0.093% |
| nested | `Array[Seg(Point, Point)]` | 16050 | 16013 | −0.231% |
| tuple | `Array[(Int, Float)]` | 23796 | 23738 | −0.244% |
| tag field | `Array[Dot(Colour, Int)]`, tag is an `i32` leaf | 15871 | 15834 | −0.233% |
| `Int64`/`Bool` repeat | `Array[Point(Int64, Bool)]` via `Array.repeat` | 15248 | 15208 | −0.262% |
| set/slice/concat | `Array[Point]`, `set` loop then slice+concat | 16305 | 16292 | −0.080% |
| reference field | `Array[Named(String, Int)]` | 15861 | 15861 | 0% (correctly not inline) |

Byte pins: flipping the default changes **no** pin in
`crates/emela-codegen-wasm/tests/module/bytes_stable.rs`. None of the six `PROGRAMS`, the
`TEST_PROGRAMS` entry, or the existing inline-array pin contains a reachable qualifying
array element, so their bytes are identical either way. The emitted-byte diff of the flip is
therefore exactly the inline-element code in the seven corpus programs above (the `*_agg`
runtime bodies, which the array runtime only emits when reached, and the strided descriptors),
and nothing else.

## Peak memory (deterministic)

Least `max-memory-size` in 64 KiB pages at which each build completes under wasmtime:

| Workload | Boxed | Inline |
|---|---:|---:|
| 10,000 distinct `Point(Int, Int)` (`from_list(map(range))`, then one `get`) | 7 | 3 |
| 50,000 distinct `Point(Float, Float)`, built and folded 30× (`map_range`) | 31 | 13 |
| 200,000 distinct `Point(Float, Float)` built once, folded 30× | 123 | 49 |
| 200,000 copies of one `Point(Float, Float)` via `Array.repeat`, folded 30× | 25 | 49 |

Distinct elements retain no heap box each inline (2.3–2.5× less peak). Repeating one value is
the regression to note: boxed, the array stores 200,000 references to one shared box; inline
it stores two slots per copy, so the peak roughly doubles. The existing test
`an_inline_array_of_records_fits_where_the_boxes_do_not` in
`crates/emela-codegen-wasm/tests/programs/memory.rs` pins the first row's direction.

## Executed instructions (deterministic, wasmtime fuel)

Least fuel to completion (±1M), inline ÷ boxed:

| Workload | Boxed | Inline | Ratio |
|---|---:|---:|---:|
| `map_range` build of 50k distinct points ×30, folded via `Option.or` | 415M | 499M | 1.202 |
| `Array.repeat` of one point ×200k ×30, folded | 810M | 553M | 0.682 |
| Read-only: 200k distinct points folded 30× via `Option.or` | 427M | 421M | 0.986 |
| Read-only via `match Array.get` (still boxes per read) | 463M | 457M | 0.987 |
| `Array.set` fill loop + fold ×20 | 574M | 616M | 1.073 |
| `from_list` of a recursively built list ×30 (no `map_range` fusion) | 836M | 771M | 0.923 |

The `map_range` row is the one to scrutinise: the closure returns the element's leaves, the
emitter boxes them, copies the box's slots into the array and drops the box — one allocation,
one copy and one free per element that the boxed form avoids by keeping the box. Storing the
returned leaves directly into the element slots would remove that row's regression; it is an
emitter improvement on top of this change, not part of it.

## Wall-clock timings (contaminated, not relied on)

Interleaved off/on pairs (7 per workload, AB/BA alternating) were run while other builds
were sharing the machine. In the first, cleaner session the medians separated completely:
map-build+fold 28.8 ms boxed / 37.9 ms inline, repeat+fold 43.9 / 64.6 ms, read-only
27.5 / 24.3 ms, set+fold 47.9 / 50.8 ms (the last overlapping). In a second session under
heavier load every workload's ranges overlapped and two ratios flipped sign. These numbers
are consistent with the fuel table's shape dependence (construction through `map_range`
costs more, reads about the same) but are startup-inclusive and load-contaminated, so they
support no quantitative claim either way. A timing on an idle machine, per workload shape,
remains worth having; it is not a precondition for the size and memory evidence above.

## Decision

Flip `aggregate_arrays` to on by default (`WasmOptions::default`), keeping
`WasmOptions::boxed()` as the pre-E1-step-6 representation.

(Superseded 2026-12-29 by `docs/ir-optimization-wasmagg-ab.md`: the default is off again.)

Rule invoked: `crates/emela-lir/src/opt/mod.rs` — a default change needs a reason and
approval for a size increase over 2%. Here the largest per-program increase on the corpus is
1.183% (`array_repeat`), the aggregate is +0.012%, the benchmarks shrink or are identical,
and no byte pin moves. The reason, in the same terms the E1 step 6 default was decided, is
the allocation/peak-memory measurement: distinct all-scalar elements retain no heap box
each (123 → 49 pages at 200,000 elements), and the shapes that do not benefit are unchanged
in code size within 0.4%.

Accepted trade-offs, for the reviewer: (1) `Array.repeat`/`Array.fill` of a single value
uses up to the element stride times more array memory than the shared-box form and executes
fewer instructions but touched more bytes in the contaminated timing; (2) the `map_range`
construction path boxes, copies and drops one box per element (fuel 1.20×) until the emitter
stores leaves directly; (3) a nested element whose type the `Values` analysis excludes
(cell, root signature, suspend/fiber channel, polymorphic operation) stays boxed even with
the option on. Programs that need the old representation byte-for-byte can set
`aggregate_arrays: false` or use `WasmOptions::boxed()`.
