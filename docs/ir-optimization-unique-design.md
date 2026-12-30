# Interprocedural uniqueness and static unique `Unpack` — design verification

Status: **design only**. No behaviour-changing code is proposed for commit
with this document; every step below is sized, ordered and gated so a
maintainer can stop after any step. Base:
`refactor/shared-lir-foundation` at
`c2860cfd34a6c13ac5e8329aff71c316391e6c2d`. The measurement report
(`docs/ir-optimization-measurement.md` §8) scoped this item Go
("Interprocedural uniqueness / static unique `Unpack` | **Go, scoped and measured**").

All references are to this base unless a branch is named. The LLVM native
backend is not on this base (it lives on `pre-impl/project-binary-native`);
§5.4 lists its touchpoint from inspection of that branch and deliberately
does not design it blind.

## 1. Two different runtime tests are being conflated

The plan sentence ("`em_unique` branch per `Unpack`") names one of two
distinct runtime uniqueness tests. They have different sites, different
motives and different fixes, and the design below keeps them apart
throughout. Conflating them was the main risk in the original 4–8 week
estimate.

| | Test A: `Unpack` (`drop` taken apart) | Test B: `Array.set` write |
|---|---|---|
| IR site | `Function::unpacks` entry (`crates/emela-lir/src/ir.rs:165,221-231`), written by `opt::reuse` (`crates/emela-lir/src/opt/reuse.rs:497-505`) | `Builtin::ArraySet` in a `let` (`crates/emela-lir/src/heap/rc.rs:240-245` charges the array `Consume`) |
| C emission | `if (em_unique(v)) { …move slots, keep/free cell… } else { dup moved; em_drop_shared }` (`crates/emela-codegen-c/src/emit/mod.rs:1477-1507`; `em_unique` is `rc == 1`, `emela_runtime.h:192`) | inline branch guarded by `em_array_owned_at(a,i)` = in-range ∧ `rc == 1` (`emela_runtime.h:468-470`), at `emit/builtin.rs:189` (inline-aggregate elements) and `:225` (word-scalar elements); otherwise the runtime copy path (`em_array_set`, `emela_runtime.c:869-892`, itself re-tests `rc == 1`) |
| WASM emission | load `rc`, compare `== 1`, same two arms (`crates/emela-codegen-wasm/src/emit/lower.rs:571-622`) | always calls the runtime `array_set`/`array_set_agg`, which tests `rc == 1` inside the runtime (`emit/runtime/array.rs:511`, `:940`; call sites `emit/builtins.rs:585-639`) |
| JS | **does not exist**: JS emits from Core IR (`crates/emela-codegen-js/src/lib.rs:91-102`), there is no Heap IR, no `Unpack`, no reference counting | `$arraySet` always copies (`runtime.mjs:1016-1023`); `$arrayPut` writes in place only where the Core-level `linear_arrays` proof applies (`runtime.mjs:1008-1014`, `emit.rs:1538-1546,458-481`) |
| What static proof buys | delete the else arm (dup-per-moved-slot + `em_drop_shared` + null-cell) and the compare | delete the `rc == 1` conjunct (bounds must stay unless separately proven); in C also delete the copy arm; in WASM replace the runtime call with an unconditional store |

A third existing mechanism already amortises Test B to once per loop for
some loops: `array_loops`' fast loops take the array once with
`RuntimeOp::ArrayOwn` (result has `rc == 1` by construction, see §3.2) and
rewrite covered writes to `Builtin::ArrayStoreUnchecked`
(`crates/emela-lir/src/opt/array_loops/plan.rs:536-562`,
`write.rs:741-743`). `ArrayStoreUnchecked` today only covers numeric
elements in both backends (C `emit/builtin.rs:166-180`, WASM
`emit/builtins.rs:555-583` reject `Ref` elements), which is why Test B
survives inside otherwise-fast loops over aggregate elements (§2).

**Correction to the plan text:** "all backends (C / WASM / LLVM)" insofar
as it implies JS is wrong on this base. JS has no `Unpack` and no LIR
side-maps to annotate. JS is a separate, Core-level follow-up (§5.3);
nothing in Stages 1–4 below changes JS output.

## 2. Measured evidence on this base (2026-12-29, this machine)

Method (no repository code touched; all artefacts in
`/tmp/opencode/unique-probe/`): built `emela` at `7ab62c5f` with
`CARGO_TARGET_DIR=/tmp/opencode/ir-shared-target`, generated native C for
both benchmarks into `/tmp`, counted test sites in the generated
`main.c`, then compiled *copies* of the generated C with counters
injected into `em_unique`/`em_array_owned_at` in the copied
`emela_runtime.h` (`probe.py`), and separately built clean copies with
the tests forced (§2.3) for interleaved timing (`ab.py`). Load average
was 10–30 during the probe (other tracks building in parallel) —
**timings are load-contaminated indicative medians, not quiescent**;
counts and outputs are exact. Reproduction commands are in §9.

### 2.1 Site census (generated C, `main.c` only)

| benchmark | `em_unique` (`Unpack`) sites | `em_array_owned_at` sites |
|---|---|---|
| fannkuch-redux | 2 (in `run`, the `Step.Next` match, and in a stdlib `size_arg` Option match) | 6 — `refill` 1, `next` 2, `flip` 2, `shift` 1 (the `array_loops` remainder loop; the fast loop has the single `em_array_own` at entry) |
| n-body | 1 (same stdlib `size_arg` match) | 5 — `offset_momentum` 1, `positions` 2, `attract` 2 (one source `Array.set` in `positions` appears twice: fast loop + remainder loop) |

### 2.2 Dynamic counts

| run | `em_unique` true / calls | `em_array_owned_at` calls | of which `rc == 1` | of which in-range |
|---|---|---|---|---|
| fannkuch-redux 10 | 3,628,800 / 3,628,800 | 131,070,027 | 127,804,107 | 131,070,027 |
| n-body 200,000 | 1 / 1 | 4,000,001 | 4,000,001 | 4,000,001 |

Three conclusions follow, and they reshape the design:

1. **Test A is not the benchmark cost.** In n-body the only `Unpack`
   test that ever executes is the cold stdlib one (`1/1`). In fannkuch
   the executed site is `run`'s `Step` match (3,628,799 of the calls),
   always true — worth removing its compare, but it is ~3% of the
   dynamic test executions. Test A's real constituency is the
   match/rebuild programs measured for Perceus reuse in
   `docs/optimization.md` (red-black insertion, list reverse/map, tree
   rewrite, `Std.Map`), which are not committed programs; Stage 0 (§7)
   must census them before anyone quotes a Test-A win.
2. **Test B is always `rc == 1` in n-body** (4,000,001/4,000,001) and
   would be removable by a uniqueness proof alone — *if* the proof can
   follow `bodies` from `planets()` through `offset_momentum` →
   `simulate` → `velocities`/`positions` → `attract`
   (`benchmark/problems/n-body/emela/src/main.emel:70-152`). All sites
   agree (no caller retains the array), so a whole-function summary
   suffices; no specialisation is needed for this workload.
3. **In fannkuch, some sites' arrays are *not* unique, semantically —
   `flip`'s among them.** 3,265,920 of the `em_array_owned_at` calls
   have `rc != 1` and take the copy arm. Forcing in-place writes at
   every site (probe variant) changes the output (`73196 38` →
   `-2081243 11`). `flip` is provably one of the semantic copiers:
   `run` retains `perm` across `count_flips(perm, 0)` and needs the
   un-flipped array for `next(perm, …)` (`main.emel:69-72`), and
   `count_flips`/`flip` parameters are owned-convention (each is the
   array argument of an `Array.set` in `flip`, which borrow facts
   refuse to borrow, `borrow.rs:436`), so `run` must `dup` for the
   call and `rc ≥ 2` throughout `flip`. Any design whose only tool is
   "prove the parameter unique" therefore **cannot fix `flip`** — a
   whole-function `param_unique[flip] = false` is the correct
   summary, and the win there is the different rewrite in §4.3 (take
   ownership once at loop entry, `ArrayOwn`-style, then write in
   place on the copy; the §2.3 variant doing exactly that and nothing
   else preserves the output). Note `shift` already gets that
   treatment from `array_loops` (`em_array_own` in its generated
   code); `flip` does not (generated-C evidence; §4.3).

### 2.3 Indicative upside bound (not a quiescent A/B)

Clean generated-C copies, 7 interleaved rounds, same flags as
`run.py` (`-O2 -ffp-contract=off`):

| variant | semantics | median ratio vs base |
|---|---|---|
| n-body 2,000,000, `em_array_owned_at` := in-range only (bounds kept — this is exactly the Stage-4 design) | output identical | **0.90×** (0.173 s → 0.155 s) |
| fannkuch 10, `v0 = em_array_own(v0)` inserted at `flip` entry + `flip`'s two tests removed wholesale (bounds also removed — an upper bound, *not* the design) | output identical | **0.84×** (0.358 s → 0.300 s) |

Read honestly: even the upper bound closes only a fraction of the
measured fannkuch gap (Emela-native 1.99× handwritten C, measurement report §2) —
bounds tests and call overhead in `at`/`flip` turns remain. This
mechanism is a ~0.84–0.90×-class improvement on these two benchmarks
(load-contaminated), not a 2× fix. The quiescent gate in §6 is what
decides default-on.

### 2.4 What the measurements already ruled out nearby (do not re-propose)

- **`ParameterEscape` → SRA: measured zero delta.** §7.3 of the measurement report wired
  SRA's tuple planning to the interprocedural summary in
  `crates/emela-lir/src/opt/analysis/escape.rs`
  (`Seed::FromBody` + `Calls::Summaries`): `sra_tuples` 21 → 21, every
  LIR counter identical, 0 programmes change by a byte. **This design
  does not use `ParameterEscape` as its vehicle and does not re-propose
  connecting it to SRA.** The reason is definitional, not incidental:
  escape ("may leave the function / be stored somewhere uncontrolled",
  `escape.rs:9-20`) is neither necessary nor sufficient for `rc == 1`
  — a value can non-escape yet have `rc > 1` (dup'd for a live view),
  and can escape as a return value yet have `rc == 1` (sole token
  transferred). What is reused from `escape.rs`/`borrow.rs` is only
  scaffolding: the malformed-module → `Unknown` rule
  (`escape.rs:150-156`), external callee → all-danger summary
  (`escape.rs:161-164`), arena-order determinism, and the
  `Fact<T>`/`AnalysisId` plumbing (`analysis/mod.rs:40-112`).
- Record SRA rewrites nothing on the corpus and stays off; its
  "demand" does not exist for this design either.
- `Type::Any` on hot paths: §6 of the measurement report found none in user loop bodies;
  no `Any` tracking is needed (or proposed) here.
- The existing consumers of ownership facts today are exactly one:
  `rc` cleanup's local-base borrow elision (`opt/rc.rs:67-87,141-169`,
  `LirRules::rc_borrow`). Perceus `reuse` does **not** read ownership
  (it tests at run time; `ownership.rs:40-44,59-62` — the doc fix
  listed in §8 of the measurement report already landed on this base).
  The earlier optimisation commits changed no part of this picture; it
  is re-verified above, not assumed.

## 3. The analysis: ownership with a uniqueness summary

### 3.1 Domain

One new analysis, `AnalysisId::OwnershipSummary` beside the existing
five (`analysis/mod.rs:101-112`), returning `Fact<UniqueSummary>`:

```text
UniqueSummary {
  params:  FxHashMap<FnId, Vec<bool>>,   // parallel to Function::params
  returns: FxHashMap<FnId, bool>,        // normal-return uniqueness only
}
```

Meaning, stated over Heap-IR tokens (the same token model
`heap::rc_check` balances, `rc_check.rs:3-8`):

- `params[f][i] = true` ⇔ **every** dynamic entry to `f` receives
  argument `i` with runtime `rc == 1` — the token the callee owns is
  the only reference in the heap. Only meaningful for counted (`Repr::Ref`,
  `heap/rc.rs:90-92`), owned-convention parameters. The environment
  slot (`f.env`, slot 0), borrowed-signature slots
  (`heap::rc::borrowed_param`), scalar/`Void` slots are always `false`.
- `returns[f] = true` ⇔ at **every** `Term::Return(Some(v))` of `f`,
  `v` has `rc == 1` (so a direct caller's destination receives the sole
  reference). Requires a counted return; `Fail`/`Defect` values are
  excluded in v1 (their caller-side landings are a separate question —
  §8, OQ6).

These are *precondition/postcondition* facts about the calling
convention, in the same sense `Function::borrowed` is
(`ir.rs:123-136`): written by an analysis, read by consumers, trusted
by `rc_check`-adjacent code only through the consumers that consult
them (which must deopt on `Unknown`). Unlike `borrowed`, nothing is
written onto `Function`; the summary is recomputed at the `RefCounted`
stage where its consumers (`reuse`, the Stage-4 store pass) run, so it
cannot go stale across the statement-renumbering heap passes
(`heap/copy.rs:366-370` clears the `StmtId`-keyed maps on compact —
a summary keyed by `FnId`/parameter-index is immune).

### 3.2 Intraprocedural transfer enhancements (prerequisite, independent value)

`ownership.rs` today is sound but loses facts at five holes. All five
must close before any summary is computed on top of it; each is a
local transfer rule with its own unit tests, and the first two also
help the existing `rc_borrow` consumer immediately.

1. **`Array.set` / `ArrayStoreUnchecked` destination.** Today
   `apply_uses` marks the array argument `Known(false)` and the
   destination is `Unknown` (`ownership.rs:425-443,587-598` — generic
   builtin handling). New rule: destination fact = the array
   argument's fact *before* the statement (the result is the same
   cell). Nested sets `Array.set(Array.set(a,…),…)` then chain.
   The argument variable itself stays `Known(false)` after (its token
   moved into the destination variable; conservative aliasing).
2. **`RuntimeOp::ArrayOwn` destination is `Known(true)`.** Runtime
   lemma, verified on this base in both backends: C
   `em_array_own` returns the array iff `rc == 1`, else a fresh copy
   (`emela_runtime.h:484-486`); WASM identical, including copying
   static data (`rc == 0` copies, `emit/runtimeop.rs:55-89`). So the
   result always has `rc == 1`, whatever the argument was. (This is
   the rule that makes `shift`-class loops provable; it needs no
   summary.)
3. **Compound destinations** (`If`/`Switch`/`Block`/`Loop`/`Protect`
   `dst`, today removed at `ownership.rs:470-498`): `dst` is
   `Known(true)` iff every arm's yielded/broken operand variable is
   `Known(true)` at that terminator. Implementation: the CFG builder
   already propagates states to arm-end `Node::Term`s; record the
   yielded variable's fact at each `Yield`/`Break` terminator during
   the fixpoint, then resolve each compound `dst` from its arms'
   records in one post-pass (arm-end states cannot depend on `dst` —
   scope rules it out of its own arms).
4. **Loop variables** (today removed, `ownership.rs:490-492,515-518`):
   at the `Loop` statement, `vars[k]` takes the fact of `inits[k]` in
   the pre-state; at `Term::Recur(args)`, `vars[k]` takes the fact of
   `args[k]` at the terminator. The existing CFG join at the loop head
   then computes the invariant. This is not optional decoration:
   `emela_core::tail::loopify` (`crates/emela-core/src/tail.rs:19-57`)
   turns every self-tail-recursive function — `flip`, `shift`,
   `positions`, `attract` — into exactly this shape (`vars` = params,
   `inits` = params, tail calls = `Recur`), so loop-carried uniqueness
   *is* the benchmark case.
5. **Record facts before every statement and after every statement**
   (today only after `let`s, `ownership.rs:342-348`). Consumers need:
   facts *before* a call `let` (are the arguments `Known(true)`?),
   facts *after* a `Stmt::Drop` (is the `Unpack` target unique? —
   drops are not `let`s), and facts at `Return` terminators (summary
   equation below). API: generalise `unique_after` to all statements
   and add `unique_before`. The fixpoint already computes both states
   per node; retaining them is the same asymptotic storage as today's
   let-only map. `opt/rc.rs`'s existing queries (after a view's
   defining `let`) keep their meaning.

Unchanged, deliberately: views (`field`, `tuple_get`, `list_head`,
`env_get`, `ev_lookup`, `coerce`, `as_error`, …) are `Known(false)` at
their destination — a view owns nothing. A view's *base* keeps its
fact (dup'ing an inner slot does not change the base object's `rc`),
except same-value views, as today (`ownership.rs:452-459`).

### 3.3 Summary equations and fixpoint

Let `O(S)` be the ownership facts of the module computed with entry
seeds from `S.params` (seed `Known(true)` exactly where `S.params`
says true and the parameter is counted/owned/non-env; `Known(false)`
where borrowed/env, as today at `ownership.rs:307-322`) and with call
destinations seeded from `S.returns` (direct call to `g`: destination
`Known(true)` iff `S.returns[g]`; indirect/op/external destinations
stay `Unknown` — external args are already killed in `apply_uses`,
`ownership.rs:569-572`). Then:

```text
params'[g][i]  = eligible(g,i)
                 ∧ ⋀ { arg_i is Known(true) before the statement
                       | every direct call site to g in the module }
returns'[f]    = counted-return(f)
                 ∧ ⋀ { v is Known(true) at the terminator
                       | every Term::Return(Some(v)) in f }
```

`eligible(g,i)`: counted, owned-convention, non-environment parameter
of a defined function that is **not** exported, **not** taken as a
value, **not** in `Module::error_shows`, **not** external, **not**
`constant`, and (v1) **not suspending** — mirroring the entry-edge
exclusions borrow inference already maintains
(`opt/borrow_signature.rs:205,227-230,623-642`:
`f.exported`, `functions_taken_as_values` = `FnRef`/`MakeClosure`
targets anywhere in the module, `error_shows` host-called set).
Indirect and operation calls are covered by "taken as a value"
(a function called indirectly is the target of a closure record the
module contains); handler operation functions are likewise excluded,
as the op closures of a handler value are `MakeClosure` targets
collected by the same scan (the scan should also walk
`Value::Handler` ops explicitly, so the exclusion does not depend on
where an op closure was defined).

**Fixpoint direction: greatest fixpoint (descending).** Initialise
every eligible slot to `true`, iterate the equations, only ever clear
slots, until stable. This is the opposite direction from
`escape::ParameterEscape` and `borrow` (least fixpoints, ascending
from "nothing escapes / nothing is borrowable",
`escape.rs:78-87`, `borrow.rs:43-52`), and the difference is forced
by the domain: `params` is a *precondition* whose truth at a call
site can depend on the callee's own precondition around a recursion
cycle (`flip` → `at` is acyclic, but `positions` → `positions` via
`Recur` inside the loopified body, and `velocities` ↔ `attract` are
mutual). An ascending "danger" version (start from all-shared, add
proofs) cannot prove any recursive pass-through: the recursive site's
argument is the parameter itself, unknown until assumed. The
descending version is the standard conditional-proof reading:

> Soundness sketch. Suppose the fixpoint holds. Take any dynamic
> execution (a finite trace). Entry edges from outside the module's
> direct-call graph (host, indirect, runtime) are `eligible = false`
> by construction, so a `true` precondition is only ever entered
> through a direct call site whose argument was proven
> `Known(true)` under the fixpoint assumptions. Prove the assumptions
> by induction on trace position: facts at any point of the trace
> depend only on entry seeds (justified at shallower call depth),
> on returns of calls already completed earlier in the trace, and on
> transfer rules (§3.2) that are locally sound. Recursion and mutual
> recursion are the loop-invariant case of the same induction
> (initial edge + recur edges), exactly as loop heads are justified
> intraprocedurally by repair 4.

Termination: each round clears ≥1 slot or stops; rounds ≤ total
slots (params + returns). Per round the cost is one ownership
analysis of the module — the same order of work `borrow::analyze`
already does per fixpoint round in its own analysis
(`borrow.rs:146-190`), and `rc::run` already pays one ownership
analysis per `run_heap` when `rc_borrow` is on (`opt/rc.rs:165-169`).
Mitigations if compile time bites (measure, §6): process call-graph
SCCs in reverse topological order and iterate only inside SCCs;
cache per-function facts between rounds keyed by the slots they read.
Determinism: arena order everywhere, as in `escape.rs:148`.

**Unknown callees.** External function: `returns = false`, and a call
to it kills its arguments' facts (existing `apply_uses` rule). A
function that is neither defined nor external (malformed module,
`verify`'s `MissingBody`) makes the whole summary `Unknown` — the
`escape.rs:150-156` precedent — and every consumer deopts everywhere.
Indirect/op call: arguments `Known(false)`, destination `Unknown`
(no summary exists for an unresolved callee).

**Returned-constructor refinement (deferred, §8 OQ2).** A single
`returns` bool is too coarse for one known site: fannkuch's `next`
returns either a fresh `Next` cell or the static `Done`, so
`returns[next] = false`, and `run`'s `Unpack` (the 3.6M-dynamic site)
is not flagged by the bool. The refinement — per-function fresh
outcome tags (`Ctor(CtorRef) | Tuple | Cons | MakeClosure`, seeded at
switch arms by constructor) — is real work in both the summary and
the ownership transfer. It is *not* needed for v1's intraprocedural
Stage 3 (§7), whose sites are fresh locals already provable today;
Stage 0's census decides whether OQ2 is worth its cost.

## 4. Candidate mechanisms and recommendation

### 4.1 How a proof reaches a site — three candidates

**(A) Summary-seeded in-place proof (recommended for v1).** Compute
§3's summary; consumers re-run (or reuse) ownership seeded by it and
annotate sites whose variable is `Known(true)`. No calling-convention
change, no new functions, no signature bits. Handles: all-sites-unique
parameters (n-body chain), fresh-return consumers, and — via repairs
1–2 — sites that become unique mid-function after `ArrayOwn`/
`Array.set`. Fails: mixed sites (some callers pass unique, some
shared — the summary must answer false for all), and `flip` (entry
array legitimately shared).

**(B) Static flag on the IR site (recommended as the delivery vehicle
in all variants).** `Unpack` gains a field, e.g.

```rust
/// The dropped variable is provably held once (opt::analysis::ownership
/// with opt::analysis::unique_summary): backends emit only the
/// moving arm, without testing the count.
pub unique: bool,
```

at `ir.rs:221-231`; the single construction site is `reuse.rs:499-505`.
For Test B sites the flag cannot live on `Builtin` (a Core enum —
a new variant or per-site field there ripples into intrinsics, ceval
and the JS backend, the cost the plan already rejected for
`array_pipeline`); use a `Function` side-map keyed by `StmtId`,
following the `drop_kinds`/`unpacks`/`reuse` precedent
(`ir.rs:154-171`): e.g. `unique_stores: FxHashSet<StmtId>` for `let`s
whose value is a static-unique `ArraySet`. Both flags default to
"not proven", so an unannotated module emits today's code bit-for-bit
in C/WASM.

**(C) Specialisation copies (deferred).** Copy the callee per
unique-parameter pattern (bitmask over parameters), rewrite proven
direct sites (including recursive sites inside the copy) to the copy,
keep the original for indirect/host/other sites. Precedents exist:
handler copying (`opt/handlers`), closure-SRA specialised copies
(`opt/closure_sra`), monomorphisation copies. Soundness is per-site
discharge rather than a global fixpoint — attractive — but the costs
are structural: code growth on every mixed site (directly against the
2% rule, §6), `FnId` proliferation interacting with reachability
pruning, scheduler/root lists (`prepare.rs:243-246,258-273`), dump
and snapshot churn, and a copy budget to design. It also still does
not help `flip`. **Defer unless Stage 0's census shows mixed-site
parameters are the dominant loss** (the census counter is specified
in §6 precisely so this decision is measured, not argued).

### 4.2 Recommendation

**A + B, staged; C and the constructor-indexed refinement deferred by
measurement.** Reasons: (i) no code growth — flags only delete arms,
so the 2% size rule can only improve per flagged site (modulo the one
new WASM runtime function in §5.2); (ii) no calling-convention change
— `Function::borrowed`, `heap::rc::value_uses` modes and `rc_check`
token accounting are untouched (§5.1 verifies the `Unpack` token
model is branch-invariant); (iii) every stage is independently
revertible behind a `LirRules` flag, matching `drop_spec`'s opt-in
precedent (`opt/mod.rs:262-270`); (iv) the two benchmark shapes that
matter are both covered — all-unique chains by A, `flip` by §4.3 —
without specialisation.

### 4.3 The `flip` shape: take ownership at the loop head

For loop-carried arrays that are written in place, the correct
rewrite when the entering array may be shared is the one
`array_loops` already performs for turns it accepts: take the array
once (`ArrayOwn` — copy iff shared, then sole-owned), then write in
place, under the `written_in_place` conditions of `plan.rs:536-562`
(array only read/measured/written/handed on; after a write only the
new name is used; every non-defect exit has written it). `flip` is
not fast-looped today (no entry `em_array_own` in its generated code,
while `shift`'s structurally similar turn has one); the visible
structural difference is that `flip`'s turn calls the helper `at()`.
Closing that eligibility gap is an `array_loops` change, not an
ownership change — but the two compose: after an `ArrayOwn` the
ownership repair 2 makes the loop variable `Known(true)` from the
head onward, so Stage 4's annotated store then applies inside the
loop. This
design therefore *consumes* `array_loops`' predicate rather than
duplicating it, and Stage 5 (§7) is scoped as an `array_loops`
eligibility extension coordinated with that pass's owners. Semantic
guardrail, from §2.2: the `ArrayOwn` must happen at the point where
the original semantics first *copies on write* anyway (the first
`Array.set`), so aliasing callers still never observe the writes —
`written_in_place`'s conditions are exactly the proof that this
holds, and the fannkuch force-probe failure is what happens when the
rewrite is applied *without* the copy.

## 5. Touchpoints, per crate and backend

### 5.1 `emela-lir` (the bulk of the work)

| file | change |
|---|---|
| `src/ir.rs:154-231` | `Unpack.unique: bool` (Test A); `Function::unique_stores: FxHashSet<StmtId>` (Test B side-map). Both are comments-plus-fields in the existing style; no other `Function` field changes. |
| `src/opt/analysis/mod.rs:101-112` | `AnalysisId::OwnershipSummary`; cache doc update. |
| `src/opt/analysis/ownership.rs` | repairs 1–5 (§3.2); `unique_before` API; entry seeding parameterised by a summary (the current `analyze(m)` becomes the unseeded special case, preserving `opt/rc.rs`'s consumer bit-for-bit). |
| `src/opt/analysis/unique_summary.rs` (new) | §3.3 equations, eligibility scan (reuse `borrow_signature::functions_taken_as_values` extraction — it is currently private at `borrow_signature.rs:623`; lift or share), fixpoint, `Fact::Unknown` on malformed modules. Tests beside it in the existing style (`escape.rs` fixture pattern). |
| `src/opt/reuse.rs:447-505` | at `Unpack` construction, set `unique` from seeded ownership at the drop (needs repair 5's after-drop facts). `reuse` keeps its runtime test for every unflagged site — creation criteria (`cell`/`plain`/`by_value`, `:219-273`) unchanged. |
| `src/opt/mod.rs` | `Stats` fields `unique_unpacked`, `unique_stores`, `unique_deopts` (+ `merge`, + the merge test at `:728-810`); `LirRules` flags `unique_unpack` / `unique_stores` (default **off** until §6's gate passes, following `drop_spec`; `all()`/`none()`/test at `:818-854` updated); stage wiring in `run_heap_with` (`:540-583`): annotate Test A inside `reuse::run` (it already runs last, after `switch` compaction — statement ids are final there), Test B in a small pass immediately before it, both computing the summary once from the module as it stands at that point. |
| `src/heap/copy.rs:353-370` | `unique_stores` follows `unpacks`: cloned by `empty_like`, cleared by `compact` (StmtId-keyed). `Unpack.unique` rides inside the cloned struct — no change. |
| `src/analysis/reach.rs:584` | add `unique_stores.clear()` beside `f.unpacks.clear()` in the referenced-but-never-called stubbing. |
| `src/verify.rs:581-590` | optional cheap sanity: a `unique_stores` entry's statement is a `let` of `ArraySet` with counted array. The `Unpack` checks are unchanged — the flag is a whole-program fact the verifier cannot re-derive locally (same trust posture as `Function::borrowed`, which `rc_check` reads). |
| `src/heap/rc_check.rs:314-324` | **no change.** Token accounting is branch-invariant: unique arm moves slot tokens to the moved variables, shared arm `dup`s them — `rc_check` credits one token per moved variable and one for the cell either way. Stating this explicitly matters: it is why the flag cannot unbalance the verifier. |
| `src/dump.rs:339-348` | print ` unique` after a flagged drop / store, so censuses (§6) are a grep over dumps. |
| `tests/analysis/ownership.rs`, `tests/analysis/consistency.rs` | transfer-repair tests (ArrayOwn always-true incl. static arg; nested `Array.set` chain; compound/loop joins; pre-statement facts) and seeded-entry tests. |
| `tests/opt/reuse.rs` (+ a new `tests/opt/unique_stores.rs`) | end-to-end: flagged `Unpack`/store shapes, deopt shapes (borrowed param, suspending fn, indirect call, external callee, finalizer type — §5.5), dump markers. |

### 5.2 Backends on this base

**C** (`crates/emela-codegen-c/`):
- `src/emit/mod.rs:1477-1507` (`unpack`): if `unpack.unique`, emit
  only the then-arm (rest-slot drops in slot order, cell assign or
  `em_cell_free`). No `em_unique` call is emitted.
- `src/emit/builtin.rs:182-236` (`ArraySet`): for a flagged statement,
  replace `em_array_owned_at(a,i)` by the bounds half only
  (`index >= 0 && index < EM_ARRAY_LEN(a)`, macro already in
  `emela_runtime.h`) and delete the copy arm; the out-of-range arm
  still falls through to `em_array_set`/`em_array_set_agg`, which
  raise the identical defect after dropping the array
  (`emela_runtime.c:871-878,966-975`) — defect message, order and
  drop are unchanged. Covered shapes in v1: inline-aggregate
  (`:185-206`) and word-scalar (`:224-232`). **Excluded in v1:**
  word-reference elements (today always the runtime `em_array_set`
  at `:221`) — an inline version must additionally replicate
  drop-old-element/`dup`-new-value ordering (`emela_runtime.c:883-890`);
  defer until a workload needs it (§8, OQ3).
- Snapshot updates under `tests/snapshots/` are intentional-diff-only
  (flagged sites lose their else arms).

**WASM** (`crates/emela-codegen-wasm/`):
- `src/emit/lower.rs:571-622` (`unpack`): if `unpack.unique`, skip
  the `rc` load/compare/`if` entirely and emit the then-arm.
  `emit/runtime/alloc.rs:100` (whether `drop_block` is needed at all)
  is unaffected: a flagged cell-less unpack still frees via
  `drop_block`, exactly as today's then-arm does.
- `src/emit/builtins.rs:585-639` (`ArraySet`): today this always
  calls runtime `array_set`/`array_set_agg`. For a flagged statement,
  call a new runtime function (added in `emit/runtime/array.rs`
  beside `array_set:511`/`array_set_agg:940`) that keeps the bounds
  check and defect construction verbatim but unconditionally stores
  in place — i.e. `array_set` minus its `rc == 1` branch
  (`array.rs:560-576`). Emitting it through the existing `rt(name)`
  on-demand mechanism means modules with no flagged site pay nothing;
  modules with one pay one small runtime function, which §6's size
  census must account per-programme.

**JS**: no change in v1 (§1, §5.3). A JS analogue would be a
Core-level proof feeding `$arrayPut` — `linear_arrays`
(`emit.rs:1538-1546`) already does this for `Expr::Loop` variables
whose tail use is linear; `flip` fails it because `at()` calls
mention the array. Extending that eligibility is the JS track's
analogue of §4.3 and should be designed with the JS backend, not
assumed here.

### 5.3 The LLVM coordination touchpoint (not on this base)

Inspected read-only via `git show pre-impl/project-binary-native:…`:
the branch has the same `Unpack` struct (`crates/emela-lir/src/ir.rs:221`
there) and an `unpack()` emitter
(`crates/emela-codegen-llvm/src/emit/mod.rs:1364` there) emitting a
`RuntimeFn::Unique` test with then/else arms mirroring C's. Touchpoint
when the branches meet: read `Unpack.unique` there and emit only the
then-arm (mechanical), plus whatever its `ArraySet` path is
(`crates/emela-codegen-llvm/src/emit/builtin.rs` and `emit/array.rs`
exist there; their shapes were **not** audited for this design). The
flag is additive with a `false` default meaning today's behaviour, so
the LIR change is safe to land before the LLVM emitter reads it.
Owner and timing are OQ4 (§8).

### 5.4 Driver / pipeline

No driver change: LIR flags are programmatic only (precedent,
`opt/mod.rs:80` — "no command-line flag is added"). `prepare.rs`
needs nothing: the summary is computed inside `run_heap` from the
module as it stands. One deliberate non-feature: scheduler/entry
roots are not threaded into the analysis; suspending functions are
excluded wholesale in v1 instead (§3.3 eligibility), which covers
the runtime-entried functions that matter for `reuse` (already
skipped, `reuse.rs:67-69`) and is conservative everywhere else.

### 5.5 Contract risks and how each is excluded or proven

| risk | exclusion / proof |
|---|---|
| **Finalizer-holding types.** A wrongly-flagged site could run a slot finalizer at the wrong time/count. | Three layers. (1) `reuse` already only creates `Unpack` for plain, non-error, non-host enums/tuples/lists (`reuse.rs:219-248`, `plain()`/`cell()`), and the flag never changes *which* references are released — the flagged arm is byte-for-byte today's runtime-true arm. (2) Belt-and-braces v1 rule: never flag when the dropped/stored value's type may hold a finalizer — deep predicate `may_hold_finalizer` (`crates/emela-core/src/opt/reduce/zeta.rs:327-370`) is Core-private (`pub(in crate::opt)`), so Stage 3 needs either a visibility widening in `emela-core` or a small LIR-side equivalent over `Type` (OQ5). (3) `Any`/`Handler`/`Evidence`/`Cell` top-level types are `Known(false)` by construction (not counted or view-like), so they cannot be flagged anyway. |
| **Aliasing through aggregates/cells.** Value stored into a list/array/map/cell, later read back under another name. | Ownership transfer kills `Known(true)` on every consuming use (`value_uses` modes: containers `Consume`; all builtin args except named reads are killed, `ownership.rs:587-597`; `Cell.set`/`Map.insert` are builtins). A value read back (`Field`/`ListHead`/`env_get`/…) is a view: `Known(false)`. The one subtle case — dup'ing an inner slot does not change the *base* object's `rc` — is modelled correctly today (§3.2, views paragraph) and is what makes base-object uniqueness claims sound. |
| **Handler / fiber / suspend boundaries.** | (1) `reuse` skips suspending functions entirely (`reuse.rs:67-69`), so no `Unpack` exists to flag there; Stage 4 likewise excludes `suspends` functions from its consumer in v1. (2) Summary eligibility excludes suspending callees (§3.3). (3) Values saved into a suspend frame are `Known(false)` at the saving statement (`ownership.rs:461-468`) and carried vars are killed at `Recur` today / re-derived positionally under repair 4 — a saved variable can only become `Known(true)` again via a repair-1/2 destination, which is a fresh token state, sound. (4) Handler-op functions are taken-as-values ⇒ `params = false`; `Fiber`/`Handler`/`EvExtend` constructor args are consuming uses ⇒ caller facts die there. (5) Indirect/op/external calls: args killed, destinations unknown (§3.3). |
| **Borrowed parameters.** A borrowed param's caller keeps its token; `rc` at entry is the caller's count, not 1-by-construction. | Ownership already seeds borrowed params `Known(false)` (`ownership.rs:318-321`); the summary forces `false` for `borrowed_param` slots (§3.1). Double guard: seed `Known(true)` only if the *signature* (`Function::borrowed`) also says owned — see the stage-consistency obligation in §8, OQ7. |
| **Observable defect / drop order.** | Test A flag: identical drops in identical order as today's then-arm (rest slots ascending in both C and WASM emitters); the deleted else-arm's dups were unobservable counting. Test B flag: bounds/defect path is the *same runtime call* on out-of-range (§5.2), and the in-range store is the same store; for scalar/aggregate elements no element drop is involved. `ArrayOwn` insertion (§4.3) drops at most a non-last reference (unobservable) or copies — the `array_loops` precedent (`plan.rs:545-547`: "costs no copy that was not made before"). Evaluation order, effect counts and `with` releases are untouched (no statement moves). |
| **Static data (`rc == 0`).** `em_unique` is false for statics; a flag must never claim them. | Statics reach destinations as `Const`/view facts (`Known(false)`, `ownership.rs:433-434`) or as returns whose `Known(true)`-at-return fails; the empty-list/`Done` case is exactly why `returns[next] = false` in §3.3. `ArrayOwn` of a static still yields `rc == 1` (runtime lemma, §3.2 repair 2) — verified in both backends' sources. |
| **Error values.** | `plain()` excludes error enums from `Unpack` creation (`reuse.rs:245-248`); `Fail` returns are excluded from `returns` (v1). Flagging never applies to a `Fail` operand. |
| **Defect/failure landings.** A landing path might observe a value the main path thinks unique. | The ownership CFG includes landing edges with pre-statement states (`ownership.rs:203-221`); argument facts at a call are read *before* the statement from those same states, and landings join with the post-state in which consumed args are already `Known(false)` for subsequent sites. Repairs record pre/post per statement (repair 5) without changing edge structure. |
| **Cell reuse across iterations.** | Unchanged: the flag does not alter `Unpack.cell`, `Function::reuse` placement, or `reuse`'s loop deopts (`reuse.rs:29-31` contract). A flagged site's cell lifetime is exactly today's runtime-true path. |

## 6. Measurement gate (pre-registered)

No default flip on load-contaminated numbers (the measurement report's warning
applies verbatim). The gate has four parts; all must pass.

**Counters and markers (Stage 0, ships with the flag-off code).**
`Stats::unique_unpacked`, `Stats::unique_stores` (flagged sites);
`Stats::unique_deopts` split by reason where cheap (borrowed/env
param, suspending, taken/exported/host-called, finalizer type,
arg-not-known-true at some site, summary `Unknown`). Dump marker
`unique` (§5.1) so a census over the corpus is: build each programme,
grep its dump. The census also counts the **mixed-site** class
(params with some-but-not-all sites proving unique) — that number,
not taste, decides whether specialisation (§4.1C) is ever built.

**Dynamic census.** Re-run §2.2's generated-C counter method on the
benchmarks *and* on committed versions of the `docs/optimization.md`
reuse shapes (tree insertion, list reverse/map, `Std.Map` insertion —
Stage 0 must commit these as programmes, since they currently exist
only as prose measurements). This gives true-positive rates per site
class before any consumer exists.

**Quiescent A/B.** Quiet machine (load average < 1 verified before
and after), interleaved rounds ≥ 9, medians with quartiles, harness
max sizes (`fannkuch-redux` 10, `n-body` 2,000,000), native + WASM
(JS excluded — §5.3), outputs byte-identical, plus binary/WASM sizes
and `build s` for the compiler itself (the summary fixpoint is new
compile-time work; benchmark builds must not regress beyond noise).
Comparison arms: flag off / flag opt-in / (candidate) default.
**Decision rule:** default-on requires either fannkuch-native *or*
the reuse-shape corpus to improve ≥ 3% median quiescent, with no
other workload regressing beyond noise, on top of §6's correctness
gate. (This doc's own probes give 0.90×/0.84×-class *upper bounds*
under load; they motivate the gate, they do not pass it.)

**Correctness and the 2% size rule.** Per the plan's gates and
`opt/mod.rs:77-84`: `cargo test` for affected crates;
`EMELA_OPT_DIFF_FULL=1 cargo test -p emela-driver --test tests opt_diff`;
WASM `bytes_stable` and C snapshot diffs audited to flagged sites
only. Size: because flags only delete arms, growth should be ≤ 0 per
site; the one additive item is WASM's `array_set_unique` runtime
function (§5.2), emitted once per module that uses it. Census it
over the 212-programme WASM corpus as §7.2 of the measurement report did: any single
programme growing > 2% needs the rule's explicit approval with a
measured runtime gain, even if the corpus total shrinks. A programme
with one flagged store and a tiny body is the foreseeable case.

## 7. Sub-steps, sizes, order

Estimates are focused person-days for an engineer already familiar
with the LIR passes, including tests. LOC ranges are diff size, not
design effort. Each step is independently landable and revertible.

| step | content | size | exit gate |
|---|---|---|---|
| **S0. Census** | Committed reuse-shape programmes; generated-C dynamic probe script under `benchmark/`; `Stats` counters + dump marker for candidate sites computed from *today's* intraprocedural ownership (no consumer). | 3–4 d, ~300 LOC | Numbers in the PR: flagged-fraction per corpus class, mixed-site count, dynamic true-rates. Decides §8 OQ2/OQ3 empirically. |
| **S1. Ownership repairs (§3.2)** | Transfers 1–5 + `unique_before`. Analysis-only; existing `rc_borrow` consumer may improve (watch `rc_borrow_pairs` move — a good sign, not a regression). | 5–10 d, ~600 LOC + tests | `tests/analysis/{ownership,consistency}.rs` green; `opt_diff` clean (analysis-only ⇒ output must be byte-identical except any `rc_borrow` improvements, audited). |
| **S2. Summary analysis (§3.3)** | `unique_summary.rs`, eligibility scan, descending fixpoint, `AnalysisId`. Read-only. | 5–10 d, ~700 LOC + tests | Unit fixtures: recursive pass-through proves; one shared site kills; indirect/exported/external/host-called kill; fresh-return proves; static-arm return does not (§3.3 OQ2 shape pinned by test). Dump on benchmarks shows expected `params`: n-body chain true, `flip` false. |
| **S3. Test A flag (intra first, summary second)** | `Unpack.unique`, `reuse` sets it (S3a: unseeded ownership — covers fresh-local sites, the majority; S3b: seeded — covers cross-boundary sites), C+WASM emitter arms, `LirRules::unique_unpack` default off. | 4–6 d, ~400 LOC | Snapshot/byte-pin diffs are flagged sites only; §6 dynamic census re-run on generated C shows zero `em_unique` at flagged sites. |
| **S4. Test B annotated store** | `unique_stores` side-map + pass (seeded ownership, `ArraySet` shape filter: inline-agg + word-scalar C; WASM runtime fn), `LirRules::unique_stores` default off. Ref-element word stores excluded. | 8–12 d, ~700 LOC | n-body generated C/WASM: `em_array_owned_at` gone from `positions`/`attract`/`offset_momentum`, present elsewhere; fannkuch unchanged except via S5. |
| **S5. `flip`-class loops** | Find why `flip`'s turn is not fast-looped (turns containing direct calls such as `at()` are the visible difference from `shift`) and close that eligibility gap so it fast-loops with entry `ArrayOwn` under the existing `written_in_place` predicate (coordination with `array_loops` owners; §4.3). | 5–10 d, ~300 LOC in `array_loops` | fannkuch generated C shows entry `em_array_own` in `flip` and no copy arm in its loop; output identical; `array_loops` corpus size census within §6 rule. |
| **S6. (deferred, census-gated)** | Constructor-indexed `returns` (OQ2) and/or specialisation for mixed sites (§4.1C). | 2–4 wk if triggered | Only if S0/S2 censuses show the loss is material. |

Order rationale: S1 before S2 (the summary is only as good as the
transfer functions it iterates); S3a before S2 would also work and
S3 is split so the intraprocedural win does not wait on the
fixpoint's soundness argument being reviewed; S4 after S2 because
its n-body sites are exactly the cross-boundary ones; S5 last
because it is a different pass's eligibility problem and its win
(0.84×-class upper bound) does not block S3/S4's. Total to S4: the
S0–S4 estimates above sum to 25–42 focused person-days
(3–4 + 5–10 + 5–10 + 4–6 + 8–12), i.e. **5–8.4 focused weeks** for
one engineer working sequentially. That straddles the plan's 4–8
week envelope and exceeds it at the top end; fitting inside the
envelope would need the low ends of every range, parallelism, or
trimmed scope, none of which the table assumes. On the table's
order the first user-visible win (S3a, part of S3's 4–6 d) comes
after S0–S2 (13–24 person-days), so it cannot land in ~2 weeks;
every step can still be stopped without leaving the tree
half-rewired. Default flips for S3/S4 happen only through §6.

## 8. Open questions for a maintainer (before coding S2+)

- **OQ1 — Entry-edge completeness for the summary.** §3.3's
  eligibility mirrors `borrow_signature` (exported / taken / 
  `error_shows`), plus v1's wholesale `suspends` exclusion. Is that
  sufficient on this base — in particular, are there runtime-called
  functions that are none of {exported, taken, error-show,
  suspending}? (Scheduler roots are computed in `prepare.rs:243-246`
  but not stored on `LirModule`; borrow inference has the same blind
  spot and ships. Confirm or accept explicitly.)
- **OQ2 — Constructor-indexed `returns`.** Needed only for
  mixed-outcome returns like `next` (`Next` fresh vs `Done` static).
  S0's census should count how many dynamic `Unpack` sites sit behind
  such returns before this is designed.
- **OQ3 — Ref-element `ArraySet` inline store.** Excluded in v1
  (§5.2). Any committed workload that needs it? (Candidate:
  `Array[Node]` updates in tree programmes.)
- **OQ4 — LLVM coordination.** Who owns the `Unpack.unique` read and
  `ArraySet` shape audit on `pre-impl/project-binary-native` (§5.3),
  and does it land before or after this design's S3?
- **OQ5 — `may_hold_finalizer` in `emela-lir`.** Widen the Core
  predicate's visibility or duplicate it LIR-side (§5.5)? A duplicate
  risks drift; a widening touches `emela-core`'s opt module contract.
- **OQ6 — Fail/defect values in `returns`.** v1 excludes them. Is a
  `returns_fail_unique` ever needed, or do landings already make
  error-value `Unpack` impossible (`plain()` excludes error enums,
  so probably never)?
- **OQ7 — Stage consistency of borrow facts.** The summary computes
  at `RefCounted`, where `borrow::analyze` recomputes facts that
  `borrow.rs:81-88` warns differ from the pre-rc stage, while
  `ownership.rs:318` consumes them at that stage today (with the
  production `rc_borrow` consumer as evidence). The seeded summary
  must use the *signature* (`borrowed_param`) as the authority for
  entry seeds, with borrow facts only where `ownership` already uses
  them — confirm this reading, and whether S2 should instead compute
  at `StateMachines` (with `insert_borrow_signature`) and carry the
  summary across `insert_rc` (FnIds are stable; statements are not,
  but the summary is not keyed by statements).
- **OQ8 — JS follow-up ownership.** Is the JS analogue (§5.2,
  extending `linear_arrays` or a Core-level summary) in scope for the
  same milestone, or a separate track? the measurement report's JS gaps (fannkuch
  7.74×, n-body 11× vs handwritten C) are larger than anything here,
  but they are not caused by ownership tests.
- **OQ9 — Default-on approval route.** §6 pre-registers ≥3%
  quiescent + ≤2% size. Who approves a >2% single-programme WASM
  growth from the one new runtime function if the census finds one?

## 9. Reproduction of §2 (this doc's only measurements)

```console
mkdir -p /tmp/opencode/unique-probe
cargo build --bin emela
cp target/debug/emela /tmp/opencode/unique-probe/emela
/tmp/opencode/unique-probe/emela build --target native \
  --out-dir /tmp/opencode/unique-probe/fann \
  benchmark/problems/fannkuch-redux/emela
/tmp/opencode/unique-probe/emela build --target native \
  --out-dir /tmp/opencode/unique-probe/nbody \
  benchmark/problems/n-body/emela
grep -c 'em_unique('  /tmp/opencode/unique-probe/fann/main.c    # 2 (+1 em_drop_shared pair)
grep -c 'em_array_owned_at(' /tmp/opencode/unique-probe/fann/main.c  # 6
grep -c 'em_unique('  /tmp/opencode/unique-probe/nbody/main.c   # 1
grep -c 'em_array_owned_at(' /tmp/opencode/unique-probe/nbody/main.c # 5
python3 /tmp/opencode/unique-probe/probe.py   # counter-injected copies -> §2.2
python3 /tmp/opencode/unique-probe/ab.py      # clean forced copies   -> §2.3
```

`probe.py`/`ab.py` exist only under `/tmp/opencode/unique-probe/`
(they patch copies of generated C, never the repository). No
repository source was modified for this document; `git status` is
clean except this file.
