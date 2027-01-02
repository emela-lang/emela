# Optimisation architecture

## Purpose and non-goals

Emela optimises at compile time, in layers: the Core IR is reduced and fused, the LIR chooses
representations and manages references, and the backends choose layouts and prune code. Every
rewrite must be classifiable as one of these layers and must state the equation it applies, the
observable behaviour it keeps and the case where it gives up.

This document is the map. It does not repeat the rules: a rewrite's preconditions, postconditions,
the behaviour it preserves and when it gives up are in the rustdoc of the pass that makes it.

The non-goals are a movement of work to run time (no JIT, no runtime profiling, no
self-modifying code), a general deforestation or supercompilation of user functions, and any change
to observable behaviour. Optimisation never appears in `spec/` as a guarantee.

## Layers

```text
Core IR (target-neutral, before monomorphisation)
  1 reductions      β ζ η ι δ, elimination of an escape, sinking of an
                    allocation into the branch that reads it, reuse of a
                    matched value, constant folding, algebra
  2 fusion          range / map / fold / filter over List and Array, Option
                    and Array.get or Bytes.get, strings
  3 loops           unswitching, removal of loop-invariant loop variables,
                    split of a loop variable into its fields;
                    loop-invariant motion and induction variables are
                    reserved
  4 analyses        effects and defects, uses, call graph, ranges
Monomorphic Core IR (after monomorphisation)
  5 handlers        a function that gets a handler known at compile time is
                    copied for it, and the lookup of the handler and the call
                    of its closure become a direct call
  5 unmade values   in a program that waits, the code that only a value that
                    nothing makes would reach is removed
  5 δ stage         one pass over the monomorphic copies: forwarding of a
                    let-bound read to its use, the Option fusions on
                    Array.get and Bytes.get and `array_map`, whose element
                    type is concrete only here, with ζ for the bindings they
                    leave, and then δ, the rule of 1 with the same budget,
                    run where a callee that was effect-polymorphic before
                    (a higher-order wrapper) is concrete. ζ then removes
                    the parameter bindings δ left, β applies a let-bound
                    lambda δ copied in with a wrapper body (each argument
                    bound once, in order, before the body, as β's contract
                    in layer 1), the same forwarding, Option fusions and
                    `array_map` run on the reads δ and β exposed, and ζ
                    removes the copies they bind. The CoreFns identity map
                    is rebuilt through Monomorphized::origins, so the
                    reserved bundled functions stay calls. Apart from the
                    `elementwise` group (below), which also runs in this
                    stage after δ and before compile-time evaluation, no
                    other rule or fusion law runs here; compile-time
                    evaluation (below) follows it.
LIR (after lowering; heap passes after reference counting)
  5 LIR             analyses: escape, liveness, borrow, ownership;
                    passes: cells stored in the record they are a field
                    of, loops over arrays without the tests that are
                    known to hold (before reference counting), SRA of
                    tuples and records, functions that return the parts of
                    a value, reads of a product moved before a field of it
                    is consumed, rc cleanup with the borrow elision, DCE,
                    borrow inference, switch normalisation, removal of
                    frames that only return, and closure
                    devirtualisation with closure SRA.
                    Drop specialisation is implemented but opt-in because
                    its measured size cost has no measured runtime gain.
                    Reuse (C4) moves what a match binds out of a value held
                    once and writes the next constructor of the same size
                    into its cell; it is on by default.
                    Suspension frame pruning is reserved.
Lowering and code generation
  6 representation  string concat, owned `String.append` and `concat` (shared
                    analysis), value records (shared `Values` analysis; on by
                    default in the WASM backend since E1 step 6, and in C
                    where eligible), inline array elements (shared
                    `ArrayElementForm`; opt-in in WASM (`aggregate_arrays`, off
                    by default; see the inline-array-elements record below)
                    and in C with by-value values), tagging, dead code and import
                    pruning, switches, one C function for the copies whose C
                    is the same, one WASM function for those whose code is
                    the same
Runtime
  A fixed implementation of reference counting, allocation, strings and
  the scheduler. It is not an optimisation layer: no JIT, no runtime
  profiling, no self-modifying code.
```

The analyses in layer 4 and in layer 6 are shared: a rewrite consumes a tested analysis and
gives up when the analysis answers `Unknown`.

The WASM backend holds a record or tuple whose leaves are all scalars by value by default: a span
of locals or parameters, one per leaf, and a flattened call signature (E1 step 6). The measurement
that decided it left the WASM size unchanged (the median per-item delta is 0.0% and no item moves
by more than 0.7%) and cut the allocations of the native record loops from 20,002 to 2 and from
60,002 to 2. A value is still boxed where a
boundary stores one reference: a list head, an enum payload, a closure capture or environment
slot, `Any`, and an array element. The entry thunk, exports, externals, constants and error shows
keep the boxed form, so a type used there stays boxed everywhere, and two results stay boxed
because their runtime path carries one word: a result of more than one leaf of a suspending
function or operation, or of a call that may suspend, and a function value passed to a fiber
operation together with its parameters and result. An array element is stored inline when the
shared `ArrayElementForm` gives an all-scalar record or tuple and `aggregate_arrays` is on; the
element layout comes from `emela-lir` rather than the WASM emitter. `aggregate_arrays` is off by
default (it is opt-in; see below). `WasmOptions::boxed()` selects the
representation from before E1 step 6.

### Inline array elements: a default flip measured and reverted before merging

`WasmOptions::aggregate_arrays` is **off by default** (opt-in). Turning it on by default was
measured and reverted before merging; the measurement behind
that attempt (on the shared-LIR base, `values` on in
both builds): of the 209 programs of `crates/emela-codegen-c/tests/programs` that lower for
WASM, the 203 that build change only where an array element is an all-scalar record or
tuple — seven programs, an aggregate growth of 0.012% and a largest single growth of 1.183%
(`array_repeat`), inside the rule in `crates/emela-lir/src/opt/mod.rs` that a default change
needs a reason and approval only for a size increase over 2%. The `n-body` benchmark (an
`Array[Body]` of six `Float`s) shrinks by 0.057% at the codegen level (the driver build fails
in either form on the missing `sqrt` external); `fannkuch-redux`, `binary-trees` and the
empty program are byte-identical, as is every program pinned in `bytes_stable.rs`. Distinct
elements no longer retain a heap box each: 10,000 `Point`s need seven 64 KiB pages with boxed
elements and three inline, and a 200,000-element array of distinct `Point`s needs 123 pages
boxed and 49 inline (the least `max-memory-size` at which each build completes under
wasmtime). Repeating one value is the exception: the boxed array shares one box, so 200,000
copies of one `Point` need 25 pages boxed and 49 inline. Wall-clock timings on a machine
with other work running were not consistent enough to quote; the executed-instruction counts
(wasmtime fuel) move by shape: `Array.repeat` of one value executes 0.68 of the boxed count,
a `map_range` build followed by a fold 1.20 (the closure's result is boxed, copied into the
element slots and dropped), and reads of an already-built array about 0.99. The full record
is `docs/ir-optimization-wasm-aggregate.md`.

The measurement report (`docs/ir-optimization-measurement.md`, §7.2) ruled No-Go on the same evidence
plus one record-array probe that was about 11% slower in CPU time with the option on, and
asked for a quiescent re-measure. That re-measure (`docs/ir-optimization-wasmagg-ab.md`,
interleaved CPU-time rounds with wasmtime fuel and peak pages as
deterministic controls) confirms the probe regression and finds it is shape-dependent:
the earlier record-array probe (an `Array.map` construction plus `Array.get` reads per repetition) is
1.08–1.11× in CPU time and 1.16× in fuel with the option on; a `map_range` build followed
by a fold is 1.25–1.28× in CPU time and 1.20× in fuel; reads of an already-built array of
distinct elements are 0.93–0.96× in CPU time, 0.99× in fuel and 49 pages against 123;
`Array.repeat` built per repetition executes 0.68× the fuel but takes 1.25–1.34× the CPU
time and doubles peak pages (25 to 49). The seven corpus programs with a qualifying shape
are neutral in fuel (within 0.9%) and grow by at most 1.17% in size. Because the option is
global (there is no per-shape switch), because the construction idiom (`Array.map`,
`from_list` of a mapped range) regresses in both CPU time and fuel with no fuel offset on
those shapes, and because the peak-memory gain for distinct elements reverses for a
repeated value, the default stays off. The option stays available; re-enabling it
should wait for the `map_range` emitter to store the closure's leaves directly instead of
boxing, copying and dropping them, followed by the same A/B.

The C and WASM backends share the eligibility and leaf-layout analysis in
`emela-lir::analysis::values` (`Options::c` and `Options::wasm`), the array element representation
in `emela-lir::array` (`ArrayElementForm`), and the analysis of owned `String.append` and
`concat` in `emela-lir::analysis::owned_append`. The C emitter applies the runtime descriptor contract for
an inline array element (`EM_KIND_ARRAY`, `refs[0] = false`, `value_size = 8 * slots`) and for
the box of one element (`EM_KIND_FIELDS`, all `refs` false, same `value_size`). C holds an
eligible record or tuple in a padded C struct and inlines an array element when its type has a C
by-value layout; WASM uses flattened scalar leaves and inlines an element with `aggregate_arrays`
on (a nested all-scalar element requires `values` on so its boxed form is the flattened leaf span).
Where a C by-value aggregate needs a reference, it allocates a box with
`value_size = 8 * leaves.len()` and `refs` all false (`em_box_value`), writing one 8-byte word per
leaf; reading a box back unboxes it. The C backend's `inline_functions` heuristic stays a
C-specific hint.

In the WASM and C backends, the result of a function passed to an operation with type parameters of
its own (`start[A]` of `Tasks`) stays boxed as well: the operation has one implementation, which
takes every `A` as a reference.

### Default change: closure devirtualisation and closure SRA

Closure devirtualisation (E5/PR-037) and closure SRA (C5/PR-043, closure half) run by default. This
is a default change, not a rule change: their contracts, preconditions, deopts and counters are
unchanged, and a build that sets the flags off gets exactly the previous output. The default changed
because, with both on, the `effects` benchmark measured 0.86–0.91x on WASM and 0.85x on C across
the isolated and integrated runs,
the WASM output of the other 16 benchmark cases was byte-identical, and the passes are covered end to
end by `crates/emela-driver/tests/opt/closure_sra.rs`.

The same shape, `|n| n + 1` made and only called in one function, is what E5 turns into a direct call
and what closure SRA removes the record of; the lifted function is specialised on its scalar
captures and the record and its `env_get` reads disappear. Neither pass moves an allocation it
cannot prove, a drop point or a frame: see their rustdoc for the exact contract.

The measured code size follows the same split: the WASM component of `effects` shrinks by 96 bytes
and that of `mixed-app` by 90, and every other benchmark case keeps its exact bytes. The C source of
the two cases grows (by 6.2% and 3.3%) because closure SRA keeps the original lifted function and
adds the specialised copy, while the linked native binary shrinks slightly (104 and 96 bytes).

### Default change: every implemented fusion law

`fusion::Laws::default` turns on every implemented law (the reserved `array_pipeline` has no body).
Two laws were added beside the D3 pipeline laws: `fold_filter`
(`List.fold(List.filter(xs, p), init, g)`) and `map_filter` (`List.filter(List.map(xs, f), p)`).
Before the laws run, a `let`-bound call of a bundled collection function that is read once, by the
first evaluation after the binding that is not inert, is forwarded to that read (`fusion::forward`),
so a pipeline whose stages are named is fused like a nested one. The effect analysis no longer
counts an integer division or remainder by a literal other than zero as a possible defect, which is
what lets most steps of a pipeline be fused. The contracts are in the rustdoc of the passes.

Measured on the native target (minimum of three runs, this machine): a range pipeline of
`map`, `filter` and `fold` over a million elements, twenty times, went from 4.46 s to 0.007 s, the
same whether the stages are nested or named.

### Handlers known at compile time

`opt::handlers` runs once on the monomorphic Core IR, before the δ stage. Lowering passes the
handlers in scope as a table; a `with` in the program says what is in it. The pass follows the table
from the `with` through the calls and copies each function for the handlers it gets. In the copy the
call of an operation is a direct call of the operation's body, the function takes what the handler
captured (its state) instead of the table, and δ then copies a small operation into its caller.

One copy serves every state of a handler, and a function that does not look an effect up is not
copied for its handler. The number of copies of a function, the depth of handlers inside one another
and the growth of the module have limits; a call over them stays a lookup. So does a call whose
handler is not known: one that a branch picks, a handler held in a value, and the table a function
value gets when it is called, so the body given to `State.run` is not resolved while the body of
`with State(…)` is.

Measured on the native target (Apple M3, gcc 16.2.0, the median of three runs, cycles for one turn
of a loop that calls operations): a handler with a state went from 12.4 to 3.3, and `get` and `set`
of `with State(…)` from 12.7 to 3.2. On WASM the same loops, start included, went from 0.22 s to
0.17 s and from 0.31 s to 0.18 s for 20 million turns; on JS the time did not change. The WASM output
of the examples is the same or up to 8% smaller, and the C source the same or up to 14% smaller.

A handler that no call can reach is then removed: a table keeps only the handlers of effects that
something looks up, and a binding with a release stays for its init and its release, without the
handler. If nothing that may suspend is left in the program, `opt::suspension` clears the marks of
the functions, and the program has no scheduler. The layer `Process` opens the handlers for HTTP and
TCP, whose operations wait, so before this every program that opens it had the scheduler. A program
that opens `Process` and only prints went from 154 KB to 8 KB on JS, from 126 KB to 16 KB on WASM,
and from 18,257 to 342 lines of C.

`Exit.attempt` is a function of the scheduler. It asks whether an interruption unwinds the fiber, and
notes that the program goes on after a defect. In a program that cannot suspend no fiber is
interrupted and nothing reads the note, so both calls have a constant for an answer, and a program
that only attempts has no scheduler either. The 13 such programs of the tests shrank by 62% to 92% on
JS, by 56% to 98% in C and by 44% to 82% on WASM: the shortest went from 303 KB to 6 KB of C. For four
of them the compiler executed 14% to 22% fewer instructions on C, and clang 57% to 85% fewer at `-O0`.
`Cause.raise` calls a function of the scheduler too: it raises a copy of the cause, and notes about the
copy what is noted about the cause. That call has a constant for an answer as well.

### Code for values that nothing makes

The scheduler is a module of the library written in Emela. The same queues and waits serve tasks,
withs, clocks and calls of the host, so a program that only waited for the host had the code for all
of them. `opt::unmade` runs on a program that keeps the scheduler, after its handlers are resolved.
It starts with the roots and no value, and follows the code that can run: a constructor that this code
applies makes a value, and an arm can run only if a value that it matches is made. What the fixed
point leaves out cannot run. The pass removes those arms, the bodies of functions with a parameter
that has no value, and the bodies of operations that nothing calls; the functions that only they
called go when the module is monomorphized again.

A constructor counts for the type it is applied at. So a map of tasks, into which the scheduler
inserts, does not keep the code that balances a map of sleepers, into which only a clock does. Where
a value may get another type (a function type stands for one with more effects, and `Any` for every
type) it counts for the whole enum.

The target calls some functions of the scheduler for every launch, and the others only for something
that the program does: a release that raised, a release that may suspend, a call of the host that
suspends, a suspension point (`Scheduler` in `ir.rs` says which). The pass counts one of these as
called once code that can run does it, and gives the others a body that is never run. So a program
without a release loses the code that notes the failure of one.

Measured on the 124 programs of the tests that wait: the output shrank by 16% on JS, 12% on C and 9%
on WASM, and by up to 31%, 29% and 23% for a program that only waits for the host. The compiler
executed 4% to 8% fewer instructions for five of them on C, since the later passes and the backend get a
smaller module, and clang 10% to 25% fewer at `-O0`. In a program without the scheduler the pass found
next to nothing (0.0% to 0.1% of the output), so it does not run there. Following the program for the
calls that the target makes took away another 4% of the output on JS, 5% on C and 7% on WASM, and up
to 36%, 43% and 44% for a program that waits for the host and has no release.

### Compile-time evaluation (ceval)

After the δ stage on the monomorphic Core IR, `opt::ceval` evaluates every expression that is
closed under the values already known and does nothing observable, with an interpreter bounded by
a fuel of interpreter steps per module, and writes the value in its place when the value has a
constant form (a literal, a tuple, a constructor or a list of bounded size). The interpreter
implements the operations with the targets' semantics and stops at anything else: an operation
that reaches the host, a failure, a suspension, a defect, a `with` that has a release, a builtin it
does not implement, or the end of the fuel. A stopped expression stays as it was, so behaviour does
not change; only running time, code size and compile time do. An expression that comes to one of
these whatever its variables are is not started, so that the closed expressions in it are evaluated
once. Calls of self-recursive functions are remembered by their arguments within one evaluation,
until a cell is made. An `Array.set` writes in place when nothing else holds the array, as at run
time. Work on a whole array, string or value (a copy, an `Array.repeat`, a comparison) takes fuel by
its size, and a string counts by its length in the size of a value written back.

This moves work from run time to compile time, which the non-goals above exclude for runtime
profiling and JIT but not for evaluation at compile time. The module budget is 10^8 steps in
a release build of the compiler and 10^6 in a debug build. For `emela test` it is 10^5 steps in
either build, shared by the test functions and their dependencies. Tests take no arguments,
so even a large computation may be closed. The smaller budget leaves such work to the target
while still folding inexpensive calls.

### Failures that are handled where they are raised

Three rules work together on a small check such as `Option.or_fail` with an `escape` around its call.
δ copies the check into its caller, although it fails. If every failure in the target of the `escape`
is then the last thing the target does, and its arm is known, `escape` puts the arm in the place of
the failure and removes the `escape`. The error was an argument of the check, so the success path
would still make it; `sink` moves it into the branch that fails.

A guard such as `if bad { fail E }` with more after it has its failure in the value of a `let`. If only
one branch of that value returns, `escape` moves what follows into it, which puts the failure last.
It does so only where the `escape` then disappears: elsewhere the `let`s stay in one chain for the
fusions. The `escape` stays if any other `let` value may fail, or if a `loop` or `with` in it may. After
monomorphisation δ does not copy a function that fails, because the other two rules do not run
again: with those copies, a derived decoder was about 5% slower on native.

Speedup on loops of such calls (x86-64, gcc 14, wasmtime, Node 26):

| | native | WASM | JS |
|---|---|---|---|
| `or_fail` with an `escape` around it | 1.8 | 2.0 | 1.8 |
| a chain of small checks with one `escape` | 1.0 | 1.6 | 1.6 |
| three `Dynamic.index` | 2.9 | 1.8 | 1.1 |
| a derived decoder of a record | 1.0 | 1.1 | 1.0 |

The output of the 285 programs measured shrinks by 0.1% on JS in total, and by less on WASM. A
function that calls such checks many times in a row grows, by up to 34% on JS and 17% on WASM.

### Representation and runtime: linear growth

- C and WASM: a `String.append` or a `concat` (an interpolation or chained `String.append` of three
  or more pieces) whose first piece is dropped in the run of drops directly after it, before any
  drop that unpacks a value (`emela_lir::analysis::owned_append`), consumes that piece. A uniquely
  owned String then grows in place, moving to a block of at least twice its length when it is full,
  so a loop that adds to the end of an accumulator (`"#{acc}#{x}"`, `"#{acc},#{x}"`) is linear
  instead of quadratic (200,000 three-piece appends: 36.7 s to 0.011 s on C and 8.7 s to 0.021 s on
  WASM). An accumulator that is not the first piece (`"#{x},#{acc}"`), or that something else still
  holds at each step, is copied every time.
- `Std.Json` and `Std.Dynamic.Number` read a String in place, by the units of the target
  (`Rootstock.Repr.unit_at` and `slice_units`): UTF-16 code units on JS, bytes elsewhere. The low IR
  has no such builtins: there a String and a Bytes are one object, and lowering gives the read and
  the slice of a Bytes. Reading and writing JSON takes a quarter to a half less CPU time on Node,
  where a String had to be encoded first, and the same as before on C and WASM.
- JS: an array that a loop variable holds and the loop uses linearly (reads, then an `Array.set`
  passed to the next iteration, directly or through `let` and branches) is copied on the first
  `Array.set` of an evaluation of the loop and written in place after (`linear_arrays` in
  `emela-codegen-js`). 100,000 direct writes: 18.9 s to 0.09 s.
- Both runtimes: the run queue (JS), the fibers of a run and the children of a scope (C), and the
  lines and values of `Semaphore` and `Queue` (both) take an element out in constant time while
  keeping the order. 100,000 tasks in one `Task.map`: 3.66 s to 0.027 s on C and 3.3 s to 0.4 s on
  JS; 300,000 values through a `Queue`: 6.05 s to 0.01 s on C and 6.24 s to 0.15 s on JS.
- The scheduler (`Rootstock.Scheduler`): the fibers of a root and the tasks of a scope that have not
  ended are a list, the last one first (`Fibers`). One that ended stays in it until most of them have
  ended, and then all of those go, so a fiber starts and ends in constant time on average. No program
  needs the code of a map for them. 100,000 tasks in one `Task.map` take 52% fewer instructions on C
  than with a `Map` from the number of the fiber, and 19% fewer on JS.

### Arrays without lists, boxes or options

An `Array` is a function of its positions, so the traversals of the std become loops over a counter
(`array_fold`, `array_filter`, `array_map`), and `Array.sort_by` merges between two arrays. None of
them makes a `List`. The array of a `List.range` that only such a traversal reads is the counter
itself. `Array.repeat` fills its array with a builtin, so it makes no `List` either.

A fold that keeps the best element takes its accumulator apart and puts it together again for each
element. A constructor of exactly the fields that an enclosing `match` bound is replaced by the
matched value (`rebuild`), so only a better element allocates. The rule is limited to plain data:
using the matched value keeps it alive, and a field that is an array would then be held twice, which
turns an `Array.set` in place into a copy.

When the accumulator is an enum of two variants that hold only numbers, such as
`Option[(Int, Float)]`, the loop holds a flag and the numbers instead of the value, and makes the
value once, when it ends (`split_vars`). What follows the choice of the next accumulator is copied
into the branches that choose, within a budget. The accumulator has to start as a constructor: a
loop that gets it as an argument keeps the value, because it would otherwise make a new one at each
exit.

An accumulator that is a tuple or a record is held as its fields by the same pass, whatever plain
data they are, and a field that is a product or such an enum again is taken apart in its turn. A
`match` on the accumulator becomes a `match` on the one field that decides which arm is taken; where
two fields decide, the loop keeps the value. One that starts as an argument is taken apart before
the loop, unless the loop may give it back as it was. An array in a field is then a loop variable of
its own, which the loop writes in place.

Measured on folds of 200,000 elements (arm64, 200 runs, ms before and after): a running sum and
count in an `Option` 400 to 22 on native, 410 to 24 on WASM and 270 to 39 on JS; the smallest of an
`Option[(Int, Float)]` 92 to 41, 74 to 35 and 89 to 45. A fold that rarely replaces the value can
lose. One that keeps a single `Float` goes from 16 to 20 on native with clang (arm64), and from 25 to
73 with gcc (x86-64), which computes both outcomes instead of branching (16 with `-fno-if-conversion
-fno-if-conversion2`). A nearest neighbour that matches on `Array.get` in the fold, over 1,000,000
elements, goes from 106 to 177 on WASM (100 runs), where wasmtime keeps the number in a stack slot
across iterations; it gains on native and JS.

The JS backend starts a loop variable that is a Float as `+x` when no iteration needs it as an
object (`held_as_numbers`), so that V8 holds it as a number instead of making an object for it in
every iteration. An inner loop that passes nine of them on, 2,000,000 iterations: 56 ms to 34 ms
(x86-64, Node 26). A loop that is entered once and runs long gains nothing: V8 compiles it from the
middle, where it does not see the first value. A loop that ends can cost one object for each such
variable, which it would have held already: a program whose loops nearly always end at their first
test takes 1.2 to 1.5 times as long with one Float, and two to three times as long with eight.

The C backend writes an element of an array in place without a call when the array is held once, and
marks a small helper that a loop calls `inline`. The mark is a hint. With it and `rebuild`, the
machine code of the programs of `crates/emela-codegen-c/tests/programs` grew by 0.3% with gcc 13 and
by less than 0.01% with clang 21.

A read of a `Bytes` makes no `Option` where the program takes it apart at once.
`Option.or(Bytes.get(b, i), d)` is one read that gives `d` out of range (`bytes_option_or`). A
`match` on `Bytes.get(b, i)` with the two arms `Some(x)` and `None`, without a guard, is a `match`
on the read that gives -1 out of range (`bytes_get_match`): a byte is 0 to 255. `Bytes.decode_utf8`
and the comparison of two `Bytes` read their bytes this way.

On JS one shape loses: a loop over a long `Bytes` that reads with `Option.or` and makes nested
records in each iteration. In the code that V8 compiles from the middle of such a loop it no longer
removes the records, as in the same loop over an `Array`. Reading 10,000,000 bytes once goes from
about 140 to 250 ms (x86-64, Node 26).

### One loop for a chain of array operations

A library that works on arrays makes a new array for each operation: `a.add(b.scale(k)).sub(c)` of
vectors is three loops, and two of the three arrays live only until the next loop has read them. The
group `opt::elementwise` of the Core IR makes it one loop. It runs once, after monomorphisation and
δ reduction, because before them an element has a type parameter as its type and `x.add(y)` is a
call of a trait function that may do anything.

The law is `array_compose`: a loop that reads the array of another loop at its own position computes
the element itself. Five small passes bring the program into the form the law looks for, each with a
flag and a counter: names for the parts of a value (`flatten`), a field of a known record is its
argument (`project`), copies (`copy`), bindings nothing reads (`dead`), and the test of an index
that counts a loop over an array of the same size (`in_range`). The last one needs to know that two
arrays have the same size. The analysis `sizes` learns that from the checks of the program itself,
such as `if Array.size(x) != Array.size(y) { panic(…) }`. It assumes nothing about the types of a
library.

The preconditions keep the order of what a program can observe:

- The element must be total. One that divides by an `Int`, or that still tests an index, stays in
  its own loop, because its defect could otherwise come after another one.
- The array between is read only at the position of the reader, and by `Array.size`. If a program
  returns, captures or stores it, or two loops that stay two read it, it is built.
- Nothing between the two loops may write an array. An `Array.set` writes in place when nothing else
  refers to the array, and a later read by the moved element would turn the write into a copy.
- Every operation on a `Float` is the one it was, on the same operands. The results are the same
  bits.

The element is moved, not copied, and the body of a composed loop has at most `MAX_COMPOSED_NODES`
nodes. A function in which no loop is composed and no test removed is left as it was.

Not done: a loop with an accumulator as the reader. `Array.fold` and a dot product still read an
array that was built for them.

Measured on `a.add(b.scale(k)).sub(c)` of vectors of `Float` that are generic over the element
(arm64, clang, the best of five, ms before and after):

| Elements, times | native | JS | WASM |
|---|---|---|---|
| 8, 2,000,000 | 472 to 126 | 221 to 91 | 699 to 202 |
| 1,000, 40,000 | 561 to 119 | 532 to 218 | 1397 to 180 |
| 100,000, 200 | 285 to 47 | 660 to 185 | 368 to 69 |

The time the compiler takes does not change measurably for an array literal of 12,000 numbers, nor
for a chain of 400 operations.

### Loops over arrays without the tests of every turn

A turn of a loop over arrays tests each position, and before each `Array.set` whether anything else
holds the array. `array_loops` (LIR) computes in front of the loop for how many turns these tests
are known to hold, and runs those turns in a second loop without them. The old loop does the rest,
with every test, so a position outside of an array is still the same defect in the same turn. An
array that the loop writes in every turn is taken once, in front of the new loop, and then written in
place. An array made from the numbers of a range is filled by such a loop too.

Which of the two loops runs is decided at run time, by a test that is fixed at compile time and
whose two sides give the same result, as for the unswitch. The operations of a turn stay in order,
and so does each sum of `Float`s: the loop gets faster because the C compiler can turn it into SIMD
instructions, which it cannot do for a loop with tests. GCC does that at `-O2` only with another cost
model, so the C source of a program with such a loop asks for it.

The same bits on every target also need a product that is rounded before it is added, which is the
flag `-ffp-contract=off` of the C compiler and not a matter of this pass.

Measured on the dense linear algebra of a library written in Emela, `n` by `n` matrices of `Float`,
in µs before and after (the least CPU time of 7 to 14 runs; arm64 with clang 21, x86-64 with gcc 13):

| | arm64, n = 3 | n = 8 | n = 64 | x86-64, n = 3 | n = 8 | n = 64 |
|---|---|---|---|---|---|---|
| matrix product | 0.076, 0.061 | 0.379, 0.162 | 142, 23.1 | 0.133, 0.129 | 0.745, 0.350 | 315, 68.2 |
| sum | 0.039, 0.024 | 0.151, 0.038 | 8.66, 0.586 | 0.076, 0.045 | 0.255, 0.067 | 13.3, 1.92 |
| Cholesky and solve | 0.179, 0.178 | 0.565, 0.465 | 42.5, 9.79 | 0.317, 0.333 | 1.03, 0.848 | 89.1, 24.0 |
| LU and solve | 0.183, 0.185 | 0.932, 0.687 | 135, 24.3 | 0.361, 0.378 | 1.72, 1.27 | 290, 57.0 |

The checks in front of a loop cost about as much as the tests of a few turns, so a loop of three
turns can lose: about 5% above.

The pass adds code. Of the 128 programs of `crates/emela-codegen-c/tests/programs` that existed before
it and build without a flag, six change, and all of them together grow by less than 0.1% in C source
and in machine code. The largest growth is 22.8% of C source and 0.5% of machine code
(`owned_updates`, a small program of loops that write arrays). The benchmark above, which is loops
over arrays throughout, grows by 6.6% in machine code with clang and by 31% in C source.

### References across a bounds check

A function value that reads an array it captures needs no reference of its own: the closure record
keeps the array alive during the call. Reference counting still puts a `dup` before the reads and a
`drop` on every path after them, and the rc cleanup removes the pair. The arm of a bounds check that
raises a defect or fails gives the reference back and leaves, so it meets no path that still holds
it and does not keep the pair. An arm that gives the reference back and goes on after the check
does.

Measured on a map over 1,000 positions that adds two neighbours of a captured `Array[Float]`, each
read behind a panicking arm, 50,000 times (arm64, ms before and after): 112 to 52 on native and 204
to 104 on WASM. The C source of the programs of `crates/emela-codegen-c/tests/programs` shrinks by
less than 0.01%: four of the 130 change.

### Reuse of matched values

Reference counting gives every variable that a `match` binds a reference, and then releases the
matched value. The release walks the same slots to take the references back and puts the cell on a
free list, from which the next constructor takes it. When the value is held once, all of this
cancels out. Three passes over the Heap IR remove it:

- Borrow inference leaves a parameter owned when a constructor of the same type could write into
  its cell. A borrowed parameter keeps its cell in use.
- `defer` moves the reference of a view down to the release of its base, on every path separately.
  A path that does not use the view loses the `dup` and the `drop`.
- `reuse` joins the `dup`s before a `drop` with that `drop`. The code tests at run time whether the
  value is held once. If it is, the slots are moved out, and the first constructor with the same
  number of slots on each path writes into the cell. A path without one gives the cell back. If it
  is not, the references are counted as before and the constructor allocates.
  The WASM backend leaves the test and the two ways to a function of its runtime (`unpack`) when one
  slot is moved out, no constructor gets the cell, and at least three references are to be released.
  Such cells are records with many fields. The components that contain the scheduler of
  `lib/rootstock`, which has several, get 3.6% to 8.8% smaller.

The cell has a variable that owns it like any reference, so the balance check of the verifier covers
it on every path, including the landings of defects and failures. A function that suspends is left
alone, because its frame would have to save the cell.
Moving the slots out without keeping the cell is possible there. It was measured with the programs of
tasks under *Cells that are fields of a record* and left out: 0.5% to 2.5% fewer instructions, and
no difference in CPU time.

Measured with five programs (arm64, user time in ms before and after, the first quartile of 9
alternating runs on a machine with other work):

| Program | Native | WASM |
|---|---|---|
| insertion into a red-black tree | 1357 to 907 | 1586 to 954 |
| `List` reversed and mapped | 325 to 84 | 483 to 102 |
| rewriting of an expression tree | 270 to 87 | 484 to 148 |
| insertion into `Std.Map` | 699 to 309 | 1003 to 645 |
| a queue of two lists | 604 to 133 | 1179 to 249 |

The test and the two ways after it cost code. The programs pinned in `bytes_stable.rs` grow by 0.3%
to 1.7%, and the two that contain the scheduler by 4.9% and 5.1%. The C source of the five programs
above grows by 1.7% to 6.3%.

The C backend leaves the two ways to a function of the runtime (`em_unpack`) when one slot is moved
out, no constructor gets the cell, and at least three references are to be released. Such cells are
records with many fields, of which the scheduler of `lib/rootstock` has several. For a cell with
fewer references (a list cell, `Some`), the code stays written out, where the C compiler sees the
count of the cell. The C source of 461 programs of this repository shrinks by 5.3% in total, and
none grows. Six programs of tasks, lists and maps execute between 0.2% fewer and 0.1% more
instructions (arm64, clang -O2).

### A product that holds its fields

A tuple or record holds a reference to each of its fields for as long as it remains live. While the
product is live, any field read from it has at least two references, which forces `Array.set` to
copy the array and stops `reuse` from claiming cells.

SRA removes local tuples and records that are built only to be read (such as `(xs, ys) match`),
including those with reference fields. Because reference counting runs later, ownership is computed
directly from the remaining field variables; aggregates that may hold a finalizer stay intact so
finalizers run at the same point. Record SRA was previously off by default because no corpus program
had an all-scalar record; with reference fields it replaces 35 records across 18 of 212 programs
with no size growth, so it is now on by default.

Measured on x86-64 (ms before and after, medians of 7 alternating runs with startup subtracted,
gcc 14 / clang / WASM): a merge sort using `(xs, ys) match` drops from 308 to 109, 315 to 111, and
646 to 153 (allocations drop from 938,000 to 80,000); a `List` pipeline with `List.sort` drops from
210 to 139, 203 to 126, and 337 to 187. Removing the tuple leaves no cell for a constructor to
reuse, yet expression-tree rewriting still improves (128 to 113, 127 to 117, 195 to 165). The
measured binaries shrink by 1% to 2%.

Products passed in from outside keep their own cell, so a record update such as
`S(cells: Array.set(s.cells, i, v), ..s)` still reads the remaining fields of `s` after the call and
keeps `s` live across it. `field_reads` runs at the end of `run_mid` (before `state_machines`) and
hoists those later reads in front of the first consuming statement after the last non-read use of
`s`, on sequences where control reaches a later read. `s` is then dead before the call, letting
reference counting, `defer`, and `reuse` move the fields out of its cell and allowing `Array.set` to
write in place. Because values are immutable and a one-variant product always has its fields,
hoisting is safe for any type that holds no finalizer. Where a read moves across a suspension point,
the frame saves the later-read fields instead of the whole product.

Measured in the same way, on programs where SRA alone makes no change:

| Program | gcc | clang | WASM |
|---|---|---|---|
| record with an `Array` of 1,024 elements, one element set | 216 to 4 | 253 to 4 | 1337 to 12 |
| same inside a suspending function | 360 to 9 | 370 to 7 | 2080 to 26 |
| nested record with an `Array` | 280 to 8 | 291 to 6 | 1388 to 18 |
| record with a `Map`, one entry replaced | 129 to 56 | 130 to 51 | 225 to 117 |
| response with a `List` of headers, entries prepended | 103 to 56 | 146 to 53 | 198 to 95 |
| order with a `List` of lines, each line rewritten | 152 to 108 | 132 to 90 | 208 to 157 |

Hoisting field reads can leave a parameter with no unconsumed view. Borrow inference then keeps that
parameter owned, so a caller that retains the value emits an extra `dup` (JSON writing makes 2% to
6% more `dup`s, with no measured change in runtime).

### Cells that are fields of a record

The scheduler of `lib/rootstock` keeps its state in records of cells. As written, each cell is an
object of its own: a fiber is fourteen objects, and a read of its state follows two references.
`cell_fields` stores the content in the field instead. It runs at the start of `run_mid`, where a
cell that a function value captures is an operand of `make_closure`, and changes a field when every
cell put into it is made next to the record and goes nowhere else, and every read of the field is
used by a read or a write of the content only. Otherwise the field keeps its cell in the whole
program. A closure that uses such a cell must not capture the record instead: a record that holds
the closure would then never be released.

A record with such a field (`EnumDef::is_mutable`) is one object that every reference sees change,
so a backend never holds it by value, stores it inline in an array, or shares one made of constants
as static data. The JS backend compiles from the Core IR and is not affected.

Measured with three programs of tasks (arm64, smallest CPU time in ms of 9 alternating runs on a
machine with other work, before and after):

| Program | Native | WASM | Allocations (native) |
|---|---|---|---|
| `Task.both` in a loop | 549 to 411 | 1194 to 896 | 45.6 to 31.0 million |
| `Task.map` over lists | 178 to 133 | 292 to 238 | 10.0 to 7.4 million |
| a producer and a consumer of a `Queue` | 40 to 33 | 93 to 78 | 2.5 to 2.3 million |

The components of these programs shrink by 4% to 5%.

### Waits at the end of a function

A function that waits pushes a frame, from which it goes on when the wait is over. Where all it does
then is to return the value it waited for, the frame only hands that value to the frame around it.
`tail_suspend` takes the suspension edge away there, and the function returns to its caller, which
asks for itself whether it came back suspended. The frame has to save nothing, the value must have
the type that the function returns, and a defect or a failure must only pass through. The verifier
accepts a missing edge at such a place only. A function without another edge is no state machine.

Measured with the same programs as above, on top of `cell_fields` (25 runs): the producer and the
consumer of a `Queue` take 0.93 of the CPU time on native and 0.91 on WASM, with 6.5% fewer
instructions. The number of instructions of the two others changes by less than 0.5%.

### Results without a cell

A function that returns `Some(v)`, a tuple or a record makes a cell that most callers read once and
free. `multi_return` rewrites direct-only, non-suspending functions in place (after `closure_sra`,
before reference counting) to return up to 2 words of parts directly: a small struct in C and
multiple results in WASM. The limit is 2 because x86-64 System V and AAPCS64 return a two-word
struct in registers (above that it spills through memory), and raising the limit to 4 showed no
further speedup. An optional value puts a `Bool` in front and uses reference-free static constants
when absent, so `reuse` drops nothing on the absent arm.

Functions that may be called indirectly (including `main` and `@test` roots), return a mutable
record (`EnumDef::is_mutable`), or return something other than a constructor or another rewritten
call keep their cell. If only some callers need the whole value, those rebuild the cell after the
call, except when the function takes its own return type and would lose `reuse`. Because backends
already hold small tuples and records by value on native, the pass mainly saves `Option` cells and
reference-bearing records on WASM. C emits `return g(args);` when results are forwarded unchanged
without a failure check.

Measured on x86-64 (limit 2 vs 0; native shows the median over 12–14 link layouts and the default
`emela build` binary; WASM is the median of 5–7 alternating runs):

| Program | Allocations (native) | Native (layouts / as built) | WASM |
|---|---|---|---|
| `Std.Bytes` hex and base64 decoding | 1,017,694 to 848,404 | 1.09x / 1.08x | 1.09x |
| scanner returning a record with a `String` | 4, unchanged | 1.06x / 1.05x | 2.17x |
| search of a tree that mostly finds nothing | 8,002 to 2 | 1.07x / 0.78x | 0.99x |
| parser returning a value and the rest | 176, unchanged | 1.08x / 0.93x | 1.04x |

The C source of 324 corpus programs shrinks by 0.07% and the WASM of 246 by 0.14% (max +1.3%).
`Option.or` (kept unexpanded for fusion) and `escape` joins that supply a replacement value still
box their results, and a function that would otherwise reuse a cell of a different type with the
same slot count can allocate one extra cell for a boxing caller (0 of 73 changed corpus programs).

## Terms

| Term | Meaning |
|---|---|
| β reduction | A function bound by a `let` and called once is replaced by its body, its argument bound by a `let`. |
| ζ reduction | A `let` of a variable or scalar literal is substituted, or removed when its binding is unused. |
| η reduction | `λx. f x` becomes `f` when `x` does not occur in `f` and the calling conventions agree. |
| ι reduction | A `match` on a known constructor takes the matching arm and binds its fields. |
| δ reduction | A direct call is replaced by the body of its definition, under a cost model and a budget. It is called *definition expansion*, never "δ-expansion". |
| rebuild | A constructor applied to the fields that a `match` bound is the matched value. |
| split | A loop variable that is an enum of numbers is replaced by its tag and fields, and a tuple or a record by its fields. |
| turn | One run of the body of a loop, from one `recur` to the next. |
| evidence | The table of the handlers in scope, which a function that uses an effect takes as its last parameter. |
| fusion | A library law replaces a producer and a consumer by one loop, so no intermediate collection is built. |
| SRA | Scalar replacement of aggregates: a non-escaping tuple, record or closure is replaced by its fields. |
| RC | Reference counting: `dup` and `drop` make ownership explicit; rc cleanup removes a pair that only borrows. |
| Perceus | The reference-counting discipline that adds `dup`/`drop` and reuses a uniquely owned constructor; borrow inference, drop specialisation and reuse are its parts. |

Reductions and fusion are rewrites of equalities. SRA, rc cleanup, borrow inference, drop
specialisation, reuse and the representation choices are conversions: they change how a value is
held, not the expression by an equality. The two are kept apart.

## Invariants

Every rewrite and analysis keeps the following.

- Preserved: evaluation order (call by value, left to right), the order and count of effects, fail
  edges and where they are caught, suspension points, the order and count of the releases of
  `with`, the points at which a drop runs a finalizer or an effect, the structure of evidence, and
  observable output: stdout, stderr, the exit code and test results.
- May change: memory use, the number of allocations, when memory is released (the position of an
  ordinary drop that runs no finalizer or effect), when a program runs out of memory; the shape of
  the IR, code size and compile time within their budgets; running time.
- Forbidden: removing, moving or duplicating an effect; removing a defect (division by zero, an
  out-of-bounds access, a failed assertion); moving a computation across the release of a
  `with`; treating a value as pure when a defect does not appear in its type; stating a
  performance guarantee in the specification; choosing a rewrite from runtime state or a profile.

A rewrite that cannot meet these gives up on that expression. Giving up is always allowed;
changing behaviour is not.

### Layer 6 backend invariants

The C and WASM backends uphold four representation invariants on top of the Heap IR contract:

- **Mixed-ref value layouts (never boxed):** A single-variant record or tuple holding at least one
  heap reference may be held by value (C structs up to 32 bytes; WASM tuples up to 4 flattened
  locals) only when a module-wide fixed-point check proves the type never crosses a boxing
  boundary: no array/list/cell/multi-variant-enum element, no closure capture or indirect/op/entry
  signature, no suspension frame, no `Coerce`, and exact `TypeId`/leaf agreement at every direct
  call, return, loop init/recur, yield, and break. Because it is never boxed, every `dup`, `drop`,
  and `unpack` acts directly on its `em_ref` leaves in field order, preserving exact Perceus
  reference counts and finalizer timing.
- **Static constant promotion (`rc == 0`):** A pure compile-time constant constructor, tuple, list
  cell, or nullary closure whose fields are all compile-time scalars or other static references
  may be emitted in read-only/static storage with `rc == 0`. `em_dup`, `em_drop`, `em_drop_block`,
  and `em_unique` treat `rc == 0` as immortal and non-unique, so a promoted object is never
  mutated in place, never reused as a Perceus cell, and never freed.
- **Unchanged-field and unchanged-box reuse elision:** When a Perceus reuse site writes a
  constructor into a uniquely owned cell (`cell != NULL`) unpacked from the same constructor, the
  emitter skips writing the header and any slot proven to still hold the same variable (and skips
  reallocating an unchanged scalar-aggregate box). Any overwritten reference slot is dropped
  before or after replacement in the same order, and on an unwind/defect path every remaining
  owned reference in the cell is still released cleanly.
- **Size-class slab allocator and string growth:** Fixed-size objects (`EM_KIND_FIELDS`,
  `EM_KIND_RUNTIME`) up to `EM_BIN_MAX` slots and short strings up to `EM_STR_BIN_MAX` slots
  (23 bytes) may be carved from contiguous 16 KiB bump slabs (disabled under `EM_ASAN`). Slab
  blocks are never passed to `free`, `realloc`, or `EM_USABLE_SIZE`: dead blocks return to
  `em_bins[slots]`, and `em_string_concat_owned` checks `old_slots <= EM_STR_BIN_MAX` before
  calling `EM_USABLE_SIZE` or `realloc`, allocating a fresh block and recycling the old short
  string when growth leaves its slot class.

## File map

| Where | What |
|---|---|
| [`crates/emela-core/src/opt/mod.rs`](../crates/emela-core/src/opt/mod.rs) | The Core IR pipeline: the order of the passes, the fixed point, `Stats`, the pass contract, and the stage after monomorphisation. |
| [`crates/emela-core/src/opt/reduce/`](../crates/emela-core/src/opt/reduce/) | The reduction kernel: `subst`, `zeta`, `beta`, `eta`, `iota`, `rebuild`, `delta`, `fold`, `algebra`, `bounds` and `cse`; and the passes of the group `elementwise`: `flatten`, `project`, `copy`, `dead` and `in_range`. |
| [`crates/emela-core/src/opt/elementwise.rs`](../crates/emela-core/src/opt/elementwise.rs) | The group that makes one loop of a chain of array operations, after monomorphisation. |
| [`crates/emela-core/src/opt/handlers.rs`](../crates/emela-core/src/opt/handlers.rs) | The static resolution of handlers and the removal of those that nothing uses, after monomorphisation. |
| [`crates/emela-core/src/opt/suspension.rs`](../crates/emela-core/src/opt/suspension.rs) | Whether a program can still suspend once its handlers are resolved. |
| [`crates/emela-core/src/opt/unmade.rs`](../crates/emela-core/src/opt/unmade.rs) | The removal of the code for values that nothing makes, in a program that can suspend. |
| [`crates/emela-core/src/opt/fusion/`](../crates/emela-core/src/opt/fusion/) | The fusion laws: the registry, their order and their budget. |
| [`crates/emela-core/src/opt/loop/`](../crates/emela-core/src/opt/loop/) | Loop transformations: the unswitch, the removal of loop-invariant loop variables and the split of loop variables that are enums of numbers, tuples or records; LICM and induction variables are reserved. |
| [`crates/emela-core/src/opt/analysis/`](../crates/emela-core/src/opt/analysis/) | The shared Core IR analyses: effects and defects, uses, call graph, ranges, equal sizes of arrays. |
| [`crates/emela-lir/src/opt/mod.rs`](../crates/emela-lir/src/opt/mod.rs) | The LIR stages (`run_flow`, `run_mid`, `run_heap`), `Stats`, the shared analyses. |
| [`crates/emela-lir/src/opt/analysis/`](../crates/emela-lir/src/opt/analysis/) | The shared LIR analyses: escape, liveness, borrow, ownership. |
| [`crates/emela-lir/src/opt/`](../crates/emela-lir/src/opt/) | The LIR passes: loops over arrays without the tests that are known to hold (`array_loops`), cells stored in the record they are a field of (`cell_fields`), SRA of tuples and records, functions that return the parts of a value (`multi_return`), reads of a product moved before a field of it is consumed (`field_reads`), rc cleanup with the borrow elision, DCE, borrow inference, switch normalisation (E4) and the removal of frames that only return (`tail_suspend`), on by default. Switch normalisation writes the canonical case form the backends read: sorted and distinct keys, one case for the bodies that are the same sequence, and a direct block when every arm is that body. Drop specialisation is opt-in: with it on the M3 measurement grew the native binary by up to 7.5% and the C source by up to 3.7%, with no measured runtime gain. Reuse (`defer` and `reuse`, C4) is on by default. Closure devirtualisation (E5/PR-037) and closure SRA of a record's scalar captures (C5/PR-043, after E5) are on by default as of the default change recorded above; suspension frame pruning is reserved. |
| [`crates/emela-lir/src/prepare.rs`](../crates/emela-lir/src/prepare.rs) | The shared pipeline from lowered Core IR to the `RefCounted` Heap IR for native backends, with validation supplied as a callback. |
| [`crates/emela-lir/src/analysis/reach.rs`](../crates/emela-lir/src/analysis/reach.rs) | The target-independent reachability analysis: called and referenced functions, performed handler operations and reachable externals, on the Flow and Heap IR. `prune_functions` removes neither-called-nor-referenced functions behind `LirRules::prune` (off by default). Both backends read the same analysis for bodies and host imports. |
| [`crates/emela-lir/src/analysis/values.rs`](../crates/emela-lir/src/analysis/values.rs) | Layer 6 by-value representation analysis (`Values`), shared by the C and WASM backends; parameterised by `Options` for their differences and `all_scalar` for flattened leaf layouts. |
| [`crates/emela-lir/src/analysis/owned_append.rs`](../crates/emela-lir/src/analysis/owned_append.rs) | The shared analysis of a `String.append` or `concat` whose first part is dropped in the run of drops directly after it, consumed by the C and WASM backends. |
| [`crates/emela-lir/src/array.rs`](../crates/emela-lir/src/array.rs) | Shared array element representation (`ArrayElementForm`, `ArrayElementLayout`): word vs inline all-scalar layout, consumed by the C and WASM emitters. |
| [`crates/emela-lir/src/symbols.rs`](../crates/emela-lir/src/symbols.rs) | The shared profiling `Symbol` / `Symbols` naming and roles. |
| [`crates/emela-codegen-c/`](../crates/emela-codegen-c/) | The C backend: representation and layout via the shared `prepare`, `Values` and `ArrayElementForm`; a canonical switch is one C `switch` with a label per key; the copies of a function whose C is the same are one C function (`merge.rs`). |
| [`crates/emela-codegen-wasm/`](../crates/emela-codegen-wasm/) | The WASM backend: representation (records and tuples by value by default, array elements inline with `aggregate_arrays` when it is set, off by default, using the shared `ArrayElementForm`), dead code elimination, and the switch encoding (`br_table` or the chain of `if`s, chosen from the canonical keys); the functions whose code is the same are one function (`emit/merge.rs`). `WasmOptions::boxed()` restores the pre-E1-step-6 representation. |
| [`crates/emela-codegen-js/src/emit/reached.rs`](../crates/emela-codegen-js/src/emit/reached.rs) | What the JS output declares: the functions that the host and the runtime may call, what those reach, and the constructors and errors in their bodies. |

A pass's rustdoc states the contract; the module rustdoc states the pipeline and the fixed
point.

## Detailed procedures

The gates are the CI workflows in `.github/workflows/`; the full differential corpus is
`EMELA_OPT_DIFF_FULL=1 cargo test -p emela-driver --test tests opt_diff`. A pass's rustdoc states its
contract and the module rustdoc the pipeline and the fixed point.
