# `sizes` order facts and `Expr::Loop` counters

Date: 2026-12-29. Base: `refactor/shared-lir-foundation` at
`c2860cfd34a6c13ac5e8329aff71c316391e6c2d`. This records what landed, the evidence
for it, what remains unimplemented and why, and whether the landed step unblocks the
accumulator-as-reader `array_compose`. `array_pipeline` stays deferred (no hot
workload shows its shape; see the measurement report) and is not touched.

## What landed

Three commits, each green on `emela-core` tests:

1. `d716058f` — order facts in `sizes`. `Terms` records `<=` / `<` between Int terms from
   comparisons known to hold (`compare`, reached from branch assumptions and `assert`),
   with the same undo discipline as equality joins: a fact learned in a branch is taken
   back when the branch ends. `prove_le` / `prove_lt` read the facts through the current
   classes, so a join made after a fact still carries it. An `ArrayMapRange` read is now
   in range when the loop end is *at most* the array size, not only when equal.
2. `5591d439` — `Expr::Loop` counters. A loop variable is recognised as a counter when
   the loop's own shape proves it (below); its term is marked natural (≥ 0). Reads at it
   are decided where they stand, with the branch they stand in. A pair `(array, index)`
   is reported in `SizeFacts::in_range` only when **every** test or default-giving read
   at it was proved; a load behind its own test is not decided there (the test is).
   `ranges::loop_guard` and `ranges::step_of` are shared (`pub(in crate::opt)`), everything
   else about the guard is parsed locally for `Int`.
3. `f2b8974a` — consumption. `reduce::in_range` needed no change (it already rewrites any
   test its facts prove, wherever it stands); the elementwise group's `has_work` gate now
   counts a bounds test inside an `Expr::Loop` body, so a body whose only loop is a
   counting loop is no longer skipped before `in_range` runs.
   (`b2a21650` drops the now-unused `Terms::equal`.)

### Facts representation

- Terms and classes are unchanged (union-find over variable / literal / field / size
  terms, natural marks). Order facts are a separate list of edges between terms, read
  through current representatives; one strict edge on a path makes the path strict.
  Edges are recorded only for `Int` comparisons between terms the walk already has
  (variable, literal, field, `Array.size`); anything else records nothing.
- An `ArrayMapRange` counter is still decided at the start of its loop (`counted`), so
  its facts hold at every point of every iteration and `array_compose` may still move
  the element read to the start of the iteration.
- An `Expr::Loop` counter is decided at the read site, so its fact may rest on the
  loop's guard branch. That is exactly why the all-reads rule exists: `in_range`
  removes the test at *any* site with the pair, so a pair is reported only if all of
  its test / `ArrayGetOr` sites were proved at their own points. Load sites behind a
  test do not block or create the fact — the test site is the one a consumer rewrites,
  and deciding the load where it stands would read the test's own assumption back as
  proof (circular). `array_compose` cannot be misled by this: it only reads loads at
  `ArrayMapRange` counters, whose facts are still loop-start facts.

### Counter recognition, and the soundness gates

A loop variable `c` is a counter only when all of these hold (the checks mirror
`ranges`, two of them widened, noted):

- `c` is `Int`; its init is at least 0 (natural class or a recorded `0 <= init`).
- The body is the let-wrapped `if` of `ranges::loop_guard`: one branch is the `Recur`
  tail, the other has no `Recur` of this loop. The guard compares `c` with a bound, and
  the branch that continues the loop is taken exactly when `c < bound` (strict).
  `<` only, not `<=`: under `c <= bound` the counter could be `Int::MAX` and `c + 1`
  would wrap; under `c < bound` it cannot, since every Int is at most `Int::MAX`.
- The bound reads **no variable of the loop** (widened from `ranges`' “not the counter
  itself”: a bound on another loop variable moves while the loop runs, and the
  no-wrap / stands-still argument needs it fixed per iteration value).
- Exactly one `Recur` site of this loop (nested loops contribute only their inits,
  which evaluate outside them; a `Recur` under a lambda disqualifies the loop), and its
  argument for `c` is `c + 1` (`ranges::step_of`, literal step 1 only).

Then `c >= 0` in every iteration by induction (init ≥ 0; each next value is the
previous plus one, taken only under `c < bound`, never wrapping), and `c < size(a)` at a
read follows from the guard's own recorded order edge plus pre-loop facts
(`bound <= size(a)` by edge or class). Reads in the exit branch, reads before the
guard, steps other than 1, and unknown inits all stay unproved — each has a test.

## Evidence

Method (as in the earlier measurements): a temporary, env-gated IR dump in `lower_with`
(`ir::dump::dump` of the final module plus the `in_range` / `bounds` counters), built at
the base and at this branch, dumped, and reverted before committing; the built binaries
were copied to private paths because the shared `CARGO_TARGET_DIR` binary can be
replaced by parallel tracks.

Synthetic trigger (range fold reading two checked arrays — the in-function loop shape
the fusions build):

```emel
fn weighted(a: Array[Float], b: Array[Float]) -> Float {
  if Array.size(a) == Array.size(b) {
    List.fold(List.range(0, Array.size(a)), 0.0, |acc, i| acc + at(a, i) * at(b, i))
  } else { panic("sizes differ") }
}
```

Before (`7ab62c5f`, `in_range=0`): both bounds tests stand in the loop
(`(i >= 0) && (i < Array.size(a))`, `(i >= 0) && (i < Array.size(b))`).

After (this branch, `in_range=2`): both gone; the loop body is

```text
loop(i%3: Int = 0, acc%4: Float = 0.0) {
  if (i%3 <[Int] hi%2) {
    recur((i%3 +[Int] 1), (acc%4 +[Float] ({
      let x%5: Float = @$Array.load_unchecked[Float](a%0, i%3)  … }})))
```

The full-module dump diff is exactly those two test removals, nothing else. The WASM
artifact is byte-identical before/after (21,006 bytes, same SHA-256): the LIR already
fronts this test for WASM, so on WASM nothing moves; the gain is at Core IR level (the
JS backend emits a size call per iteration for the surviving test shape, and a tested
element is not total for movement laws). No `bytes_stable` pin changes (suite green).

Not eliminated, deliberately:

- **`probe_dot` (`dot_loop$go`)** — dump and WASM byte-identical before/after
  (`in_range=0`). The loop is a loopified helper: its counter starts at a *parameter*
  (`i%2`), so `0 <= i` is not provable in its own body, and `size(b)` is unrelated to
  `size(a)` there. The caller passes `0` and equal-sized arrays, but δ never copies a
  function containing `Loop` (`reduce::delta::forbidden`), so no caller fact reaches it.
- **fannkuch `flip`** — dump and WASM unchanged. Three independent blockers, each
  sufficient: the guard bound is the other counter (`lo < hi`, both loop variables —
  rejected by the bound-independence gate, correctly); `hi` steps by −1; and in `flip`'s
  own body `lo`/`hi` are parameters with no relation to `size(perm)`. The last needs a
  cross-function fact, and the caller-side fact (`k = perm[0]`, `k < size(perm)`) is a
  bound on an array *element*, which `sizes` does not track at all.
- `shift` in the same program: counter init is a parameter, and the bound `r` is not
  related to `size(perm)` in its body. Same helper-init blocker as `dot_loop$go`.

## Does this unblock accumulator-as-reader `array_compose`?

No — one of its prerequisites fell, three remain. `array_compose` (`fusion/compose.rs`)
today only takes an `ArrayMapRange` reader. For an `Expr::Loop` accumulator reader it
still needs:

1. **Reader recognition and placement in `compose`.** `Collect` must register an
   `Expr::Loop` counter as a reader loop (same `Place` rules), and `Compose` must place
   the producer element's `let` where the identity `position i of b = E[i]` is valid.
   For a maprange reader that is the body start; for a counting loop the counter is in
   range only inside the guard branch, and the body also runs on the exit iteration
   with `i == bound`. Placing at the body start would evaluate `E` (with `j := i`) out
   of range there. The element must be inserted at a point dominated by the guard and
   dominating the load — inside the continuing branch, before the step — which the
   current `mapped()` rewrite (maprange lambda bodies only) cannot express.
2. **Counter facts for loopified helpers.** The motivating dot shape is a helper whose
   counter init is a parameter. `sizes` (per-body) cannot prove `0 <= i` there. Options:
   an interprocedural init summary (every call site's init ≥ 0), or specialising the
   helper at call sites with known inits. Neither exists.
3. **Crossing the call boundary.** The producer (`scaled = Array.map(a, …)`) is built in
   the caller, the accumulator loop is in the callee. δ refuses to copy `Loop`-bearing
   callees, and `array_compose` is intra-function, so even (1)+(2) would not compose
   `probe_dot` without a policy change in δ or a whole-program producer/reader match.

What did fall: for an *in-function* counting loop (the range-fold shape above, or a
fold-built loop), `facts.in_range(producer, i)` is now provable from the guard plus a
size order/equality check, and the element under the test becomes a plain unchecked
load — the precondition `compose` reads. So prerequisite (1) is now the only blocker
for in-function accumulator readers; (2) and (3) block the helper shape.

Unchanged prerequisites that still apply as before: producer `is_exact`, element total
and plain-data, no array write between producer and reader, same place, node budget,
Float operations identical.

## Follow-ups, in order

1. `compose`: admit `Expr::Loop` readers whose counter `sizes` proves, with the element
   `let` inserted in the guard-dominated prefix of the continuing branch. Reuse the
   all-reads `SizeFacts` as-is; keep the maprange path untouched.
2. Decreasing counters and moving bounds (`flip`): needs order facts between two loop
   variables carried as loop invariants (e.g. `lo + hi` constant, `lo <= hi` at entry
   only under a caller fact). Larger design; do not widen the current recognition
   piecemeal — the bound-independence gate is load-bearing for the no-wrap argument.
3. Helper-init facts: a `sizes` summary per function (`param >= 0` assumptions that
   hold at every direct call site in the module) or init-specialisation of loopified
   helpers. This is the dot-loop blocker; it is interprocedural and should be designed
   with the `ranges` induction summaries, not inside `sizes` alone.
4. Element-value bounds (`k = a[i]` implies `k < size(a)` for permutation-like arrays):
   a separate analysis; not a `sizes` extension.
5. Corpus re-measure of `in_range` firings (the measurement report counted 76) once (1) lands, to
   decide whether `bounds` (pre-mono, literal lengths) and `in_range` (post-mono,
   symbolic) still want their current split.

## Verification (this branch)

- `CARGO_TARGET_DIR=/tmp/opencode/ir-shared-target cargo test -p emela-core` — green
  (197 lib + 398 integration at final run; see the note below on count wobble).
- `CARGO_TARGET_DIR=/tmp/opencode/ir-shared-target cargo test -p emela-codegen-wasm`
  — green (38 lib + 195 integration, incl. `bytes_stable`); no pin changes.
- `EMELA_OPT_DIFF_FULL=1 CARGO_TARGET_DIR=/tmp/opencode/ir-shared-target cargo test -p emela-driver --test tests opt_diff`
  — 5 passed, 1 failed: the single pre-existing base failure, unchanged signature
  (`codegen_programs_are_the_same_with_and_without_optimisation` on the E1109
  experimental corpus: `ensure`, `option_error_operators`,
  `option_error_operators_main_fails` do not build with `--no-opt`).

Note on the shared target dir: during the runs the test count in
`emela-core` wobbled between 393 and 398 passed across identical invocations, and one
link failed with a linker bus error before succeeding on retry. Both match the
warning in the measurement report that parallel builds share this target dir; final
numbers above are from a clean re-run. Nothing rests on the difference (no test
failed in any run).

## Reviewer scrutiny points

- **Circularity of site decisions.** A load under its own test is never decided at its
  site for an `Expr::Loop` counter; test and `ArrayGetOr` sites are. Check every
  `Ask` call site in `sizes.rs` against the two consumers (`reduce::in_range`,
  `fusion::compose`) — in particular that no consumer rewrites a load site directly.
- **All-reads assembly vs unasked sites.** The fact needs every *asked* site proved.
  Audit that every site either consumer can rewrite is asked: bounds `If` conditions
  (asked on the `And` pattern during the cond walk), `ArrayGetOr` (asked), and nothing
  else. A site the walk reaches with the counter unregistered must not exist inside
  the loop's scope — registration spans the whole body walk, including nested
  lambdas and loops.
- **Lambda capture.** A read inside a lambda capturing the counter is decided with the
  state at the lambda's definition point. Sound only because Core IR capture copies
  the value at creation and the facts used are about captured values; a lambda defined
  *before* the guard proves nothing (conservative). Worth a second look.
- **The `<`-only restriction** and the no-wrap induction in `loop_counter_of`: the
  bound may be any Int expression not reading loop variables; its *value* per
  iteration is what the argument needs, and every Int value is ≤ `Int::MAX`.
- **`prove_lt` through equality classes**: `reachable` reads edges between current
  representatives; a strict edge between terms later joined equal would be a false
  fact — `le` refuses to record strict facts inside one class, and joins after the
  fact would have to join two values the fact says are ordered. That join is only
  recorded from a test known true, which cannot contradict a recorded fact. Check
  the interaction with `undo` (orders truncated to the mark; joins restored).
- **`reachable` cost**: linear scan of all recorded edges per step, per ask. Fine at
  current ask counts; a corpus compile-time regression would show here first.
