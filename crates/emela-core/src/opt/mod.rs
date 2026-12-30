//! Optimisation of the Core IR: the target-neutral pipeline after lowering, and the δ stage on the
//! monomorphic module.
//!
//! The passes work on the target-neutral Core IR, so every target gets them. [`run`] is the fixed
//! sequence; there is no generic pass framework. A build turns all of them off together with
//! `--no-opt`, so the same source can be compiled with and without them and the observable
//! behaviour compared. [`run_with`] runs the same sequence with individual reduction rules turned
//! on or off ([`Rules`], [`Options`]).
//!
//! Every pass preserves the observable behaviour of the program: evaluation order, effects,
//! failures, the order and count of the releases of `with`, and drop points. It may change memory
//! use and when a program runs out of memory (spec `[effect.handler]`, `[target.native]`). A pass
//! that cannot keep a contract gives up on that expression instead of changing it.
//!
//! # Pipeline
//!
//! [`run_with`] calls the passes in this order. A later pass may rely on an earlier one having run,
//! and says so in its rustdoc. The passes in [`reduce`] have the shape
//! `fn(&mut Module) -> RuleStats` and fill only their own counter; the older passes here have the
//! shape `fn(&mut Module) -> PassStats`; the fusion laws have the shape
//! `fn(&mut Module, &CoreFns) -> PassStats` and run through [`fusion::run`]. [`run_with`] merges
//! all of them into one [`Stats`].
//!
//! | Pass | Counter | Added by |
//! |---|---|---|
//! | `reduce::zeta` | [`Stats::zeta`] | ζ reduction (A2/PR-011) |
//! | `loop::unswitch` | [`Stats::hoist`] | Loop unswitching (A9/PR-018) |
//! | `fusion::run`: `option_or` | [`Stats::option_or`] | Option fusion |
//! | `fusion::run`: `array_get_match` | [`Stats::array_get_match`] | Option fusion |
//! | `fusion::run`: `bytes_option_or` | [`Stats::bytes_option_or`] | Option fusion |
//! | `fusion::run`: `bytes_get_match` | [`Stats::bytes_get_match`] | Option fusion |
//! | `fusion::run`: `map_map` | [`Stats::map_map`] | map fusion (D3/PR-030) |
//! | `fusion::run`: `fold_map` | [`Stats::fold_map`] | map fusion (D3/PR-030) |
//! | `fusion::run`: `filter_map` | [`Stats::filter_map`] | filter fusion (D3/PR-030) |
//! | `fusion::run`: `fold_filter` | [`Stats::fold_filter`] | filter fusion |
//! | `fusion::run`: `map_filter` | [`Stats::map_filter`] | filter fusion |
//! | `fusion::run`: `array_map_map` | [`Stats::array_map_map`] | array fusion (D4/PR-031) |
//! | `fusion::run`: `array_fold_map` | [`Stats::array_fold_map`] | array fusion (D4/PR-031) |
//! | `fusion::run`: `array_filter` | [`Stats::array_filter`] | loops over positions |
//! | `fusion::run`: `array_fold` | [`Stats::array_fold`] | loops over positions |
//! | `fusion::run`: `array_map` | [`Stats::array_map`] | loops over positions |
//! | `fusion::run`: `range_fold` | [`Stats::range_fold`] | range fusion |
//! | `fusion::run`: `range_map_array` | [`Stats::map_range`] | range fusion |
//! | `fusion::run`: `range_map` | [`Stats::range_map`] | range fusion |
//! | `fusion::run`: `string_concat` | [`Stats::string_concat`] | string builder (D5/PR-032) |
//! | `reduce::bounds` | [`Stats::bounds`] | bounds-check elimination (A11/PR-040) |
//! | `loop::invariant_vars` | [`Stats::invariant_vars`] | loop-invariant loop variables |
//! | `reduce::delta` | [`Stats::delta`] | δ reduction (A8/PR-017) |
//! | `reduce::beta` | [`Stats::beta`] | β reduction (A3/PR-012) |
//! | `reduce::escape` | [`Stats::escape`] | elimination of an `escape` |
//! | `reduce::sink` | [`Stats::sink`] | an allocation only one branch reads |
//! | `reduce::iota` | [`Stats::iota`] | ι reduction (A5/PR-014) |
//! | `reduce::rebuild` | [`Stats::rebuild`] | reuse of a matched value |
//! | `loop::split_vars` | [`Stats::split_vars`] | loop variables that are an `Option` of numbers or a product |
//! | `reduce::fold` | [`Stats::constant`] | constant folding (A6/PR-015) |
//! | `reduce::algebra` | [`Stats::algebra`] | algebraic reduction (A7/PR-016) |
//! | `reduce::cse` | [`Stats::cse`] | common subexpression elimination (A12/PR-041) |
//! | `reduce::eta` | [`Stats::eta`] | η reduction (A4/PR-013) |
//!
//! The positions are chosen for the patterns each pass exposes:
//!
//! - **ζ first.** Lowering and the previous sweep's inlining leave chains of `let` bindings;
//!   propagating copies and removing dead trivial bindings first is what lets every later pass see
//!   the names and constructors inside them. ζ only shrinks, so it cannot hide a fusion pattern.
//!   It is also what removes the `let` copies inlining leaves before the unswitch looks for a
//!   variable bound outside the loop.
//! - **The unswitch before the fusions.** It matches the bounds test the Option fusion built on
//!   the previous sweep, and runs before that fusion again so it sees the test before the fusion
//!   can reshape it. It runs before δ so that it sees the loop before a callee's body is copied
//!   into it. It removes every test the function's copy budget affords, including the tests in the
//!   loops it creates, so it does not need one sweep per test.
//! - **The fusions before δ.** A fusion matches the call the source wrote (`List.fold`,
//!   `Option.or`); expanding those functions first would dissolve the pattern. The pipeline laws
//!   (`map_map`, `fold_map`, `filter_map`) come before the range laws, because the call they build
//!   (`List.map(xs, λx. g(f x))`, `List.fold(xs, init, λa, x. g(a, f x))`) is what the range laws
//!   fuse next, in the same sweep, when `xs` is a range. The array laws (`array_map_map`,
//!   `array_fold_map`) follow them: they build the `Array.map`/`Array.fold` calls that
//!   `array_fold` and `array_map` turn into loops next, in the same sweep.
//!   `range_map_array` comes before `range_map`, which would otherwise rewrite the `List.map`
//!   inside the `Array.from_list` it is
//!   looking for. `string_concat` runs last, after the range laws, because it matches a tree of
//!   `String.append` calls and no other law builds or consumes one. The order of the laws is the
//!   registry order of [`fusion::laws`], not a second list in this pipeline.
//! - **Bounds-check elimination, then δ.** It matches the bounds test `array_get_match` has just
//!   built, and the range fusion has just built the loop whose counter bounds the index. Running
//!   it here, before δ, keeps the condition in the exact shape the fusion wrote; the constant
//!   folder and the algebraic laws would simplify a literal index's condition before the next
//!   sweep. It stays off by default until its milestone measures it (A11/PR-040).
//! - **Loop-invariant variables after the fusions and bounds-check elimination, before δ.** The
//!   loops are all there by then, but for those that monomorphization makes ([`crate::tail`]):
//!   loopification builds its loops in lowering, before the first sweep, and the range fusion has
//!   just built its own. Bounds-check elimination reads the loop exactly as the fusion wrote it,
//!   so the rewrite waits for it. δ comes after, so a callee's loop is already without its
//!   invariant variables when δ measures and copies it. The unswitch of the next sweep sees the
//!   init of a removed variable as bound outside the loop.
//! - **δ, then β.** δ expands the direct calls; β applies the linear lambdas that survived the
//!   expansion and the ones a copy brought in. β runs after δ for that reason, and both run after
//!   the fusions.
//! - **The elimination of `escape` after δ and β, before ι.** The two put the failures of a callee
//!   inside the `escape` of its caller. The arm becomes a `match` of the error, which ι removes.
//! - **Sinking after that.** The error that δ bound in front of the test of a callee is now read by
//!   the branch that fails only, and is made there.
//! - **ι, then constant folding and algebra.** δ and β expose a known constructor and a constant
//!   condition; ι removes the match, and folding and the algebraic laws simplify the values and
//!   conditions it leaves in the same sweep.
//! - **The reuse of a matched value after ι.** It replaces a constructor by the variable that an
//!   enclosing `match` took apart; ι first removes the matches of constructors that are known.
//! - **The split of loop variables after that.** By then the step of a fold is in its loop, and an
//!   accumulator that is put together again is the accumulator, which the loop passes on without
//!   making a value. The constant folder simplifies the tests it leaves.
//! - **CSE after the reductions.** Folding and the algebraic laws leave the operands of a pure
//!   expression in their simplest form, so two occurrences that were written differently but are
//!   now equal become one. CSE only rewrites `let` chains, so it neither disturbs the fusions nor
//!   hides a pattern from a later sweep.
//! - **η last.** The range fusion copies its lambda into a loop; running η before it would turn
//!   that lambda into a function value and make the loop's step an indirect call. The algebraic
//!   laws also remove forwarding bodies, which leaves more wrapper lambdas for η to see.
//!
//! δ and `escape` (when copying a small shared arm) are the only rules that may grow the program,
//! so both carry a budget; a body δ copies is simplified on the next sweep.
//!
//! # Status of the reduction kernel
//!
//! A0/PR-002 added the rules and the order above; each rule landed with its own pull request
//! (A2–A8). A10/PR-019 turns the rules of A2–A8 on by default, and `bounds` (A11/PR-040) is on by
//! default too, so [`run`] and [`run_with`] with [`Options::default`] run the pipeline with
//! `bounds` enabled. A rule whose flag is off is skipped entirely and contributes nothing to
//! [`Stats`], not even a deopt.
//!
//! `cse` (A12/PR-041) is implemented but stays off in [`Rules::default`] (see
//! `docs/ir-optimization-bounds-cse.md`); [`Rules::all`] turns it on too.
//!
//! # Fusion laws
//!
//! The fusions are library laws, not reductions of the λ-calculus: each replaces a call of a core
//! function by the operation it stands for, and each has a contract (Rule ID, Theory, Equation,
//! Preconditions, Postconditions, Preserves, Deopt, Budget, Measures) in [`fusion::laws`]. The
//! pipeline calls [`fusion::run`] once in the place of the fusion passes it used to call
//! directly; the registry order is the pipeline order, and the per-sweep budget is
//! [`fusion::MAX_FUSIONS_PER_SWEEP`]. See [`fusion`] for the flags, the reserved laws and the
//! budget's deopt rule.
//!
//! # Feature flags
//!
//! [`Rules`] has one flag per reduction rule of [`reduce`], bounds-check elimination
//! (`bounds`, A11/PR-040) included. [`fusion::Laws`] has one flag per fusion law.
//! [`Options`] holds both and is the argument of [`run_with`]; [`run`] keeps its old signature
//! and uses
//! [`Options::default`].
//!
//! [`Rules::default`] turns every reduction rule of the default pipeline on: `zeta`, `beta`,
//! `eta`, `escape`, `sink`, `iota`, `rebuild`, `delta`, `fold`, `algebra` and `bounds`
//! (A11/PR-040). `cse` (A12/PR-041) is implemented but stays off in [`Rules::default`];
//! [`Rules::all`] turns every flag on and [`Rules::none`] turns every flag off. `loop::unswitch`,
//! `loop::invariant_vars` and `loop::split_vars` are loop transformations, not reduction rules, and have no flag: they run
//! whatever the flags say.
//! The flags are a programmatic API only: no command-line flag is added.
//!
//! [`fusion::Laws::default`] turns on every implemented fusion law: the laws that were opt-in when
//! they were added (the D3/PR-030 pipeline laws, the D4/PR-031 array laws and the D5/PR-032 string
//! law) have run on the corpus and the differential tests since, so the default pipeline runs them
//! too. Only the reserved `array_pipeline` is off, and it has no body, so it never runs whatever its
//! flag says. A disabled law is skipped entirely and contributes nothing
//! to [`Stats`], not even a deopt;
//! [`fusion::Laws::none`] therefore turns the fusions off without touching the rest of the
//! pipeline. The reserved laws have no body and never run, whatever their flag says.
//!
//! # Fixed point
//!
//! [`run_with`] applies the table repeatedly, in the same order, until a whole sweep changes
//! nothing, with a cap of [`MAX_PASSES`] sweeps. The cap is only a guard: in debug builds
//! [`run_with`] asserts that the sweep converged, so a pass that never settles fails the tests
//! instead of stopping quietly. [`Stats::passes`] records how many sweeps changed the module,
//! counting one when the first sweep already changed nothing. A rule's [`Stats::deopt`] is not a
//! change and does not keep the sweep going. δ runs only in the first [`MAX_DELTA_PASSES`] sweeps,
//! because a program can give it new candidates in any number of them.
//!
//! One sweep is not enough, because the order itself creates work for earlier passes:
//!
//! ```emel
//! fn span() -> List[Int] {
//!   List.range(0, 3)
//! }
//!
//! fn main() {
//!   dbg(List.fold(span(), 0, |a, b| a + b))
//! }
//! ```
//!
//! The range fusion looks for `List.fold(List.range(…), …)`. It does not see one in the first
//! sweep, because the argument is the call `span()`; δ replaces the call by its body, but δ runs
//! after the fusions. The next sweep finds `List.fold(List.range(0, 3), …)` and rewrites it.
//! Repeating the whole table keeps the order that the fusions need and still finds the patterns δ
//! exposes. A pattern that appears only by substituting an argument into a parameter is not exposed
//! at all: δ binds each argument to a fresh local first, so the pattern has to be in the callee's
//! body. A module that is already at the fixed point takes one sweep, which changes nothing.
//!
//! # After monomorphisation
//!
//! A build checks the module and monomorphizes it after [`run`] (`crate::mono`). It then resolves the
//! handlers that are known at compile time (`handlers`, [`Stats::handlers`]), which copies functions
//! for the handlers they get, and drops what nothing uses any more: the handlers, the
//! functions, and the scheduler if nothing can suspend (`suspension`). If the scheduler stays, the
//! code that only a value that nothing makes would reach goes as well (`unmade`,
//! [`Stats::unmade`]). After that it runs one
//! further stage on the monomorphic module, through `after_monomorphization`: forwarding, the
//! Option fusion laws and `array_map`, ζ for the bindings they leave, δ reduction, ζ again for
//! the parameter bindings δ leaves, β for the let-bound lambdas δ copied in, the same
//! forwarding, Option fusions and `array_map` on what δ and β exposed, ζ once more, the
//! `elementwise` group, and compile-time evaluation. This is not a
//! second pipeline and it has no fixed point of its own; each runs once, with its existing
//! contract, budget and counter.
//!
//! `array_get_match` and `option_or` run there because they decline an element type that is a
//! type parameter, which may be instantiated with a type without representation. A generic
//! function such as `Array.sort_by` therefore keeps its `match Array.get(a, i)` until its copy
//! has a concrete element type; without the second run every element it reads is wrapped in a
//! `Some`. The run after δ is for the reads δ copies into a caller behind its parameter
//! bindings, which no earlier sweep saw in that function.
//!
//! The reason for δ is the rule's `set_params` precondition. Before monomorphisation a callee whose E or
//! R still mentions a set type parameter is left as a call, because its evidence and type
//! arguments do not substitute with [`crate::ir::TypeTable::subst`] alone. A small higher-order
//! wrapper such as `fn apply(f, x) { f(x) }` is exactly such a callee. After monomorphisation its
//! copy has no type or set parameters and no unresolved dispatch, so the same rule can copy it.
//! The WASM backend has no inliner of its own, so a call that survives the Core IR stays a call
//! there.
//!
//! The stage's invariant is that its input is monomorphic and that its [`CoreFns`] map is rebuilt
//! for the output function ids: each output function is followed through
//! `Monomorphized::origins` to the input function it copies, and then through the identity map
//! lowering built. A stale or empty map would let δ copy a reserved bundled collection function
//! (`List.fold`, `List.reverse`, ...) into every caller. See `after_monomorphization` and
//! [`reduce::delta`] for the stage and the contract.
//!
//! # Pass contract
//!
//! A reduction rule's rustdoc carries the nine lines of plan §3.4:
//!
//! ```text
//! Rule ID: the name of the rule
//! Theory: the theory it comes from
//! Equation: the rewrite, as an equation
//! Preconditions: when the rule applies
//! Postconditions: what the rule guarantees
//! Preserves: evaluation order, effects, failure edges, suspension points, drop points, evidence
//! Deopt: leave the expression alone when a precondition fails or an analysis answers `Unknown`
//! Budget: the size or cost limit, if the rule may grow the program
//! Measures: the counter and the benches it targets
//! ```
//!
//! An analysis carries the six lines of plan §3.4 (Analysis ID, Domain / lattice, Transfer,
//! Soundness, Deopt (unknown), Consumers). The older passes in this module keep the five-line form
//! they were written with:
//!
//! ```text
//! Preconditions: when the pass applies
//! Postconditions: what it guarantees (the invariants `verify` can show)
//! Preserves: evaluation order, effects, failure edges, drop points, evidence
//! Deopt: leave the expression alone when it reaches `Any`, a container, a closure capture, a
//!        saved frame or an external call
//! Measures: the benches and allocation counts it targets
//! ```
//!
//! In debug builds [`run_with`] checks the module with [`crate::ir::verify`] after every pass that
//! rewrote it, so a rewrite that breaks typing fails where it was made. Most passes of a sweep find
//! nothing to do and leave the module as the last check saw it. The module is checked once more at
//! the end, which finds a rewrite that a pass did not count.

use rustc_hash::FxHashMap;

use crate::ir::{Expr, FnId, Lit, Module};

pub mod analysis;
pub mod ceval;
pub mod elementwise;
pub mod fusion;
pub(crate) mod handlers;
pub mod r#loop;
pub mod reduce;
pub(crate) mod spec_ho;
pub(crate) mod suspension;
#[cfg(test)]
mod testing;
pub(crate) mod unmade;

/// The result of one reduction rule over one module.
///
/// A rule that applies its equation `n` times reports `applied: n`; a rule that examines a site and
/// leaves it alone because a precondition or an analysis failed reports `deopt`. A deopt is not a
/// rewrite: it never keeps the fixed-point loop going and it does not make a run non-empty.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RuleStats {
    /// Sites the rule rewrote.
    pub applied: u32,
    /// Sites the rule left alone (a failed precondition, or an analysis that answered `Unknown`).
    pub deopt: u32,
}

impl RuleStats {
    /// A rule result with `applied` rewrites and no deopt.
    pub const fn applied(applied: u32) -> Self {
        Self { applied, deopt: 0 }
    }
}

/// The reduction rules [`run_with`] may run, one flag per rule.
///
/// [`Rules::default`] turns on every rule of the default pipeline, including `bounds`
/// (A11/PR-040). `cse` (A12/PR-041) is implemented but stays off in [`Rules::default`] (see
/// `docs/ir-optimization-bounds-cse.md`). [`Rules::all`] turns every flag on, which the per-rule
/// tests use, and [`Rules::none`] turns every flag off. The loop transformations of [`r#loop`] and
/// the fusion laws of [`fusion`] are not gated here; the loop transformations have no flag, and
/// the laws have their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// ζ reduction: `let x = v in e → e[x := v]` and the dead trivial let.
    pub zeta: bool,
    /// β reduction: a linear `let f = λx.e in C[f v]`.
    pub beta: bool,
    /// η reduction: `λx. f x → f`.
    pub eta: bool,
    /// Elimination of an `escape` whose failures all have a statically known arm.
    pub escape: bool,
    /// An allocation that one branch reads is made in that branch.
    pub sink: bool,
    /// ι reduction: a match of a known constructor.
    pub iota: bool,
    /// A constructor of exactly the fields an enclosing `match` bound is the matched value.
    pub rebuild: bool,
    /// δ reduction: expansion of a direct call (inlining), within a budget.
    pub delta: bool,
    /// Constant folding.
    pub fold: bool,
    /// Algebraic reduction of Bool and integer operations.
    pub algebra: bool,
    /// Bounds-check elimination: the test of a fused `Array.get` whose index is provably in the
    /// array (A11/PR-040). On in [`Rules::default`].
    pub bounds: bool,
    /// Common subexpression elimination of a straight-line `let` chain (A12/PR-041). Off in
    /// [`Rules::default`]: measured with byte-identical WASM and native output where it fires
    /// and no measured runtime change, so it has no demonstrated benefit to carry a default
    /// change yet.
    pub cse: bool,
    /// Names for the parts of a `let`-bound value. This rule and the four after it run only after
    /// monomorphisation, in the group [`elementwise`].
    pub flatten: bool,
    /// A field of a known constructor is its argument.
    pub project: bool,
    /// Copy propagation into the loops of `ArrayMapRange`.
    pub copy: bool,
    /// Removal of a `let` that is not read and does nothing.
    pub dead: bool,
    /// Removal of an index test that is always true, because the index counts a loop over an array
    /// of the same size.
    pub in_range: bool,
}

impl Rules {
    /// Every flag on.
    pub const fn all() -> Self {
        Self {
            zeta: true,
            beta: true,
            eta: true,
            escape: true,
            sink: true,
            iota: true,
            rebuild: true,
            delta: true,
            fold: true,
            algebra: true,
            bounds: true,
            cse: true,
            flatten: true,
            project: true,
            copy: true,
            dead: true,
            in_range: true,
        }
    }

    /// Every flag off. The passes without a flag still run (see the type documentation).
    pub const fn none() -> Self {
        Self {
            zeta: false,
            beta: false,
            eta: false,
            escape: false,
            sink: false,
            iota: false,
            rebuild: false,
            delta: false,
            fold: false,
            algebra: false,
            bounds: false,
            cse: false,
            flatten: false,
            project: false,
            copy: false,
            dead: false,
            in_range: false,
        }
    }
}

impl Default for Rules {
    /// Every implemented rule of the pipeline on, including `bounds` (A11/PR-040), with `cse`
    /// (A12/PR-041) left off (see `docs/ir-optimization-bounds-cse.md`).
    fn default() -> Self {
        Self {
            cse: false,
            ..Self::all()
        }
    }
}

/// The options of [`run_with`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Which reduction rules to run. [`Rules::default`] (every default rule including `bounds` on,
    /// `cse` off) by default.
    pub rules: Rules,
    /// Which fusion laws to run. [`fusion::Laws::default`] (the implemented laws on) by default,
    /// so `Options::default()` is the pipeline from before the registry.
    pub laws: fusion::Laws,
}

/// A fn of the bundled sources that a Core IR pass matches by identity, not by name.
///
/// Lowering records the IR function of every copy(`List.fold$suspend3` too) in the map it passes
/// to [`run`]. A user's fn with the same name is a different [`FnId`], so a pass never confuses
/// the two. Inlining excludes every function recorded here: the fusions match them, and copying
/// them into every caller would grow the output. The bundled std modules are recorded by the same
/// mechanism as the core ones; a std module is reserved, so a user cannot provide its own
/// `Std.Array.map`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreFn {
    /// `Option.or`, which the Option fusion matches.
    OptionOr,
    /// `List.fold`, which the range fusion matches.
    ListFold,
    /// `List.map`, which the range and map fusions match.
    ListMap,
    /// `List.filter`, which the filter fusion matches.
    ListFilter,
    /// `List.range`, which the range fusion removes.
    ListRange,
    /// `List.reverse`, which the `List.map` range fusion calls once at the end.
    ListReverse,
    /// Another function of the core `List` module. Inlining leaves collection functions as calls:
    /// the range fusion matches some of them, and copying them into every caller would grow the
    /// output for no gain.
    Collection,
    /// `Std.Array.map`, which the array pipeline laws match (D4/PR-031).
    ArrayMap,
    /// `Std.Array.fold`, which the array fold law matches (D4/PR-031).
    ArrayFold,
    /// A function of the scheduler whose calls [`suspension`] answers in a program that cannot
    /// suspend. It is only recorded until then.
    Answered,
}

/// The bundled core functions lowering identified, by IR function ([`CoreFn`]).
pub type CoreFns = FxHashMap<FnId, CoreFn>;

/// What the Core IR passes changed in one [`run`] or [`run_with`], for tests and the differential
/// harness.
///
/// The change counters are added with the passes; a pass fills only its own. An empty `Stats` says
/// that no pass changed anything, which is what a test of a pass must not see on the corpus it
/// runs on. [`Stats::passes`] records the sweeps instead of a change, so it is set even when
/// nothing changed; [`Stats::is_empty`] ignores it. [`Stats::deopt`] records decisions a rule
/// declined, which is also not a change, so it does not keep [`run_with`] looping either.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// Bounds tests unswitched out of a loop by [`r#loop::unswitch`], with the load the test
    /// guards. The historical name; it no longer counts a `let` copied out of a loop, because copy
    /// propagation is ζ reduction.
    pub hoist: u32,
    /// Pure, total, allocation-free loop-invariant expressions hoisted by [`r#loop::licm`].
    pub licm: u32,
    /// `Option.or(Array.get(a, i), d)` rewritten to the internal `ArrayGetOr`.
    pub option_or: u32,
    /// Loop variables removed by [`r#loop::invariant_vars`] because every `Recur` of their loop
    /// passed them back unchanged.
    pub invariant_vars: u32,
    /// Loop variables split into their tag or fields by [`r#loop::split_vars`].
    pub split_vars: u32,
    /// `match Array.get(a, i) { Some(x) -> …; None -> … }` rewritten to a bounds test and a load.
    pub array_get_match: u32,
    /// `Option.or(Bytes.get(b, i), d)` rewritten to the internal `BytesGetOr`.
    pub bytes_option_or: u32,
    /// `match Bytes.get(b, i) { Some(x) -> …; None -> … }` rewritten to a `match` on a
    /// `BytesGetOr`.
    pub bytes_get_match: u32,
    /// `List.fold(List.range(lo, hi), init, f)` rewritten to a loop over an integer counter.
    pub range_fold: u32,
    /// `List.map(List.range(lo, hi), f)` rewritten to a loop that no longer builds the range's
    /// list (the result list is still built).
    pub range_map: u32,
    /// `Array.from_list(List.map(List.range(lo, hi), f))` rewritten to the internal
    /// `ArrayMapRange(lo, hi, f)`, which builds neither the range nor a list.
    pub map_range: u32,
    /// `List.map(List.map(xs, f), g)` rewritten to `List.map(xs, λx. g(f x))`: one traversal and
    /// no intermediate list.
    pub map_map: u32,
    /// `List.fold(List.map(xs, f), init, g)` rewritten to `List.fold(xs, init, λa, x. g(a, f x))`:
    /// one traversal and no intermediate list.
    pub fold_map: u32,
    /// `List.map(List.filter(xs, p), f)` rewritten to one fold that tests and maps each element.
    pub filter_map: u32,
    /// `List.fold(List.filter(xs, p), init, g)` rewritten to one fold whose step tests each
    /// element: one traversal and no filtered list.
    pub fold_filter: u32,
    /// `List.filter(List.map(xs, f), p)` rewritten to one fold that maps and tests each element.
    pub map_filter: u32,
    /// `let`-bound producer calls moved to their only use so the fusion laws see the pipeline.
    pub forward: u32,
    /// Closed pure expressions replaced by their value computed at compile time, and the bindings
    /// whose evaluated value was no longer read ([`ceval`]).
    pub ceval: u32,
    /// `Array.map(Array.map(a, f), g)` rewritten to `Array.map(a, λx. g(f x))`: one traversal and
    /// no intermediate array (D4/PR-031).
    pub array_map_map: u32,
    /// `Array.fold(Array.map(a, f), init, g)` rewritten to
    /// `Array.fold(a, init, λacc, x. g(acc, f x))`: one traversal and no intermediate array
    /// (D4/PR-031).
    pub array_fold_map: u32,
    /// Filters of an array turned into a loop over its positions.
    pub array_filter: u32,
    /// Folds of an array turned into a loop over its positions.
    pub array_fold: u32,
    /// Maps of an array turned into `ArrayMapRange`.
    pub array_map: u32,
    /// A chain of three or more `String.append` calls fused into one `Expr::Concat`, which the
    /// backend builds with one allocation (D5/PR-032).
    pub string_concat: u32,
    /// ζ reductions: let bindings substituted away, including dead trivial lets.
    pub zeta: u32,
    /// β reductions: linear lambda calls reduced to a let binding.
    pub beta: u32,
    /// η reductions: forwarding lambdas removed.
    pub eta: u32,
    /// `escape` expressions removed, with their arms moved to the failures they catch.
    pub escape: u32,
    /// Allocations moved into the one branch that reads them.
    pub sink: u32,
    /// ι reductions: matches of a known constructor removed.
    pub iota: u32,
    /// Constructors of the fields an enclosing `match` bound replaced by the matched value.
    pub rebuild: u32,
    /// δ reductions: direct calls expanded within the budget. This is the counter the historical
    /// `inline` field became in A10/PR-019; one expansion is counted here once.
    pub delta: u32,
    /// Constant foldings: an operation on literals replaced by its result.
    pub constant: u32,
    /// Algebraic simplifications: a constant side of a Bool or integer operation removed.
    pub algebra: u32,
    /// Bounds checks removed: the test of a fused `Array.get` whose index was proved to be in the
    /// array (A11/PR-040).
    pub bounds: u32,
    /// Common subexpressions removed by [`reduce::cse`] (A12/PR-041).
    pub cse: u32,
    /// Bindings moved in front of the `let` whose value they were in, and arguments of a
    /// `let`-bound constructor that got a name. This counter and the five after it are those of
    /// the group [`elementwise`], which runs once, after monomorphisation.
    pub flatten: u32,
    /// Reads of a field of a known constructor replaced by its argument.
    pub project: u32,
    /// Copies propagated by the group, also into the loops of `ArrayMapRange`.
    pub copy: u32,
    /// Bindings removed because nothing reads them and their value does nothing.
    pub dead: u32,
    /// Index tests removed because the index counts a loop over an array of the same size.
    pub in_range: u32,
    /// Loops over an array composed into the loop that read the array they built: one loop and
    /// one array less each.
    pub array_compose: u32,
    /// Higher-order recursive/loop functions specialized for a known pure lambda argument
    /// ([`spec_ho`]).
    pub spec_ho: u32,
    /// Calls of an operation of a handler known at compile time turned into direct calls
    /// ([`handlers`]).
    pub handlers: u32,
    /// Arms and bodies removed because only a value that nothing makes would reach them
    /// ([`unmade`]).
    pub unmade: u32,
    /// Sites a rule examined and left alone: a failed precondition, or an analysis that answered
    /// `Unknown`. A deopt is not a rewrite and does not keep the fixed-point loop going.
    pub deopt: u32,
    /// How many sweeps of the pipeline were needed: the number of sweeps that changed the module,
    /// counted as one when the module was already at the fixed point. A pass leaves it zero;
    /// [`run_with`] sets it. Since it stops on the sweep that changes nothing, `n > 1` means `n`
    /// sweeps changed the module and the sweep after them confirmed the fixed point.
    pub passes: u32,
}

impl Stats {
    /// Adds what `other` changed to these, and its sweeps to [`Stats::passes`].
    ///
    /// A pass returns a [`PassStats`] with `passes` zero, so merging the passes of one sweep leaves
    /// the sweep count alone; merging the results of two runs adds their sweeps.
    pub fn merge(&mut self, other: Stats) {
        self.hoist += other.hoist;
        self.licm += other.licm;
        self.invariant_vars += other.invariant_vars;
        self.split_vars += other.split_vars;
        self.option_or += other.option_or;
        self.array_get_match += other.array_get_match;
        self.bytes_option_or += other.bytes_option_or;
        self.bytes_get_match += other.bytes_get_match;
        self.range_fold += other.range_fold;
        self.range_map += other.range_map;
        self.map_range += other.map_range;
        self.map_map += other.map_map;
        self.fold_map += other.fold_map;
        self.filter_map += other.filter_map;
        self.fold_filter += other.fold_filter;
        self.map_filter += other.map_filter;
        self.forward += other.forward;
        self.ceval += other.ceval;
        self.array_map_map += other.array_map_map;
        self.array_fold_map += other.array_fold_map;
        self.array_filter += other.array_filter;
        self.array_fold += other.array_fold;
        self.array_map += other.array_map;
        self.string_concat += other.string_concat;
        self.zeta += other.zeta;
        self.beta += other.beta;
        self.eta += other.eta;
        self.escape += other.escape;
        self.sink += other.sink;
        self.iota += other.iota;
        self.rebuild += other.rebuild;
        self.delta += other.delta;
        self.constant += other.constant;
        self.algebra += other.algebra;
        self.bounds += other.bounds;
        self.cse += other.cse;
        self.flatten += other.flatten;
        self.project += other.project;
        self.copy += other.copy;
        self.dead += other.dead;
        self.in_range += other.in_range;
        self.array_compose += other.array_compose;
        self.spec_ho += other.spec_ho;
        self.handlers += other.handlers;
        self.unmade += other.unmade;
        self.deopt += other.deopt;
        self.passes += other.passes;
    }

    /// Whether no pass changed anything.
    ///
    /// [`Stats::passes`] is not a change: a sweep that changed nothing still counts as a sweep, so
    /// the `Stats` of a converged run is empty with `passes` of one or more. [`Stats::deopt`] is not
    /// a change either: a rule that declines every site did not rewrite the module.
    pub fn is_empty(&self) -> bool {
        self.hoist == 0
            && self.licm == 0
            && self.invariant_vars == 0
            && self.split_vars == 0
            && self.option_or == 0
            && self.array_get_match == 0
            && self.bytes_option_or == 0
            && self.bytes_get_match == 0
            && self.range_fold == 0
            && self.range_map == 0
            && self.map_range == 0
            && self.map_map == 0
            && self.fold_map == 0
            && self.filter_map == 0
            && self.fold_filter == 0
            && self.map_filter == 0
            && self.forward == 0
            && self.ceval == 0
            && self.array_map_map == 0
            && self.array_fold_map == 0
            && self.array_filter == 0
            && self.array_fold == 0
            && self.array_map == 0
            && self.string_concat == 0
            && self.zeta == 0
            && self.beta == 0
            && self.eta == 0
            && self.escape == 0
            && self.sink == 0
            && self.iota == 0
            && self.rebuild == 0
            && self.delta == 0
            && self.constant == 0
            && self.algebra == 0
            && self.bounds == 0
            && self.cse == 0
            && self.flatten == 0
            && self.project == 0
            && self.copy == 0
            && self.dead == 0
            && self.in_range == 0
            && self.array_compose == 0
            && self.spec_ho == 0
            && self.handlers == 0
            && self.unmade == 0
    }
}

/// What one pass changed: the same counters as [`Stats`], of which the pass fills only its own.
/// [`run_with`] merges what every pass of a sweep returns.
pub type PassStats = Stats;

/// The most sweeps [`run_with`] applies. Reaching it means a pass is not idempotent, which debug
/// builds assert against; release builds stop here rather than loop for ever.
///
/// Inlining can only expose work for the fusions once, so two sweeps that change something and one
/// that confirms are enough; eight leaves room for a future pass without making a non-converging
/// one expensive.
const MAX_PASSES: u32 = 8;

/// The sweeps in which δ runs. In a chain of functions that each handle the failure of the next one,
/// every sweep removes one `escape` and so makes one more function a candidate. The chain can be
/// longer than [`MAX_PASSES`]; what is left of it stays calls, and the last sweeps settle.
const MAX_DELTA_PASSES: u32 = MAX_PASSES / 2;

/// Runs the Core IR optimisation passes on `m` if `optimize`, and returns what they changed.
///
/// This is [`run_with`] with [`Options::default`] (every implemented reduction rule on and the
/// implemented fusion laws on). The sequence is the order in the pipeline table above, applied until a whole
/// sweep changes nothing (see the fixed-point section). `core_fns` is what lowering recorded about
/// the bundled core functions (`CoreFn`), by which the fusions recognise `Option.or` and the
/// `List` functions. With `optimize` false the module is left untouched and `Stats` is empty.
pub fn run(m: &mut Module, core_fns: &CoreFns, optimize: bool) -> Stats {
    if !optimize {
        return Stats::default();
    }
    run_with(m, core_fns, Options::default())
}

/// Runs the Core IR optimisation passes with the reduction rules and fusion laws of `options`.
///
/// The sequence is the order in the pipeline table above. A rule whose flag is off is skipped
/// entirely, so its counter stays zero; a fusion law whose flag is off is skipped entirely too and
/// contributes nothing. The loop transformations (the unswitch, the loop-invariant variables and
/// the split variables) have no flag and always run. Like [`run`], this applies the whole sweep until it changes nothing
/// and records the sweep count in [`Stats::passes`].
pub fn run_with(m: &mut Module, core_fns: &CoreFns, options: Options) -> Stats {
    let rules = options.rules;
    let laws = options.laws;
    let mut stats = Stats::default();
    let mut changed_sweeps = 0;
    let mut converged = false;
    let mut licm_budget = r#loop::LicmBudget::default();
    for pass in 0..MAX_PASSES {
        let mut sweep = Stats::default();
        // The reduction rules run in the table's order; a rule whose flag is off is skipped and
        // contributes nothing to the sweep.
        if rules.zeta {
            let done = reduce::zeta(m);
            sweep.zeta += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        let done = r#loop::unswitch(m);
        sweep.merge(done);
        check_after(m, !done.is_empty());
        // The fusion laws run in the registry's order, which is the order of the table above.
        // `fusion::run` adds their counters and verifies after each law that rewrote the module.
        fusion::run(m, core_fns, laws, &mut sweep);
        // Bounds-check elimination reads the test the fusions have just built and the loop the
        // range fusion has just built. It runs before δ (and before the constant folder would
        // simplify the condition) for the reason in the pipeline docs.
        if rules.bounds {
            let done = reduce::bounds(m);
            sweep.bounds += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        // The loops lowering and the fusions built are all here, and bounds-check elimination
        // has read the fused loops as they were written; δ copies the loops this leaves.
        let done = r#loop::invariant_vars(m);
        sweep.merge(done);
        check_after(m, !done.is_empty());
        // δ keeps the inliner's place after the fusions, for the reason in the pipeline docs. β
        // runs after it so that it applies the lambdas that survive the expansion and the ones a
        // copy brought in.
        if rules.delta && pass < MAX_DELTA_PASSES {
            let done = reduce::delta(m, core_fns, true);
            sweep.delta += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.beta {
            let done = reduce::beta(m);
            sweep.beta += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.escape {
            let done = reduce::escape(m);
            sweep.escape += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.sink {
            let done = reduce::sink(m);
            sweep.sink += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.iota {
            let done = reduce::iota(m);
            sweep.iota += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.rebuild {
            let done = reduce::rebuild(m);
            sweep.rebuild += done.applied;
            check_after(m, done.applied > 0);
        }
        let done = r#loop::split_vars(m);
        sweep.merge(done);
        check_after(m, !done.is_empty());
        if rules.fold {
            let done = reduce::fold(m);
            sweep.constant += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.algebra {
            let done = reduce::algebra(m);
            sweep.algebra += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
            let done = reduce::strength(m);
            sweep.algebra += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.cse {
            let done = reduce::cse(m);
            sweep.cse += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        if rules.zeta && rules.algebra {
            let done = r#loop::licm_with_budget(m, &mut licm_budget);
            sweep.merge(done);
            check_after(m, !done.is_empty());
        }
        if rules.eta {
            let done = reduce::eta(m);
            sweep.eta += done.applied;
            sweep.deopt += done.deopt;
            check_after(m, done.applied > 0);
        }
        stats.merge(sweep);
        if sweep.is_empty() {
            converged = true;
            break;
        }
        changed_sweeps += 1;
    }
    debug_assert!(
        converged,
        "the Core IR passes did not converge in {MAX_PASSES} sweeps (a compiler bug)"
    );
    check(m);
    // One sweep is enough to see that there is nothing to do; report that as one.
    stats.passes = changed_sweeps.max(1);
    stats
}

/// Runs the stage after monomorphisation: forwarding and the Option fusion laws and `array_map`,
/// ζ and δ reduction, ζ, β and the same forwarding and Option fusions again on what δ copied
/// in, the group [`elementwise`] and the compile-time evaluation, once each, on a monomorphic
/// module.
///
/// The input must be the module [`crate::mono`] produced, with `core_fns` rebuilt for its function
/// ids. Every rule keeps its existing budget, and there is no fixed-point loop over the stage. The
/// caller merges the returned [`Stats`] with the counters of [`run`]. [`Stats::passes`] stays zero:
/// it counts sweeps of [`run_with`], not stages. `options` turns single rules and laws off; the
/// compile-time evaluation has no flag.
///
/// The fusion laws come first, so that δ measures and copies a body without the `Some` and the
/// call. ζ runs only when one of them changed something: it removes the copies of the array and
/// the index they bind, which would otherwise count a reference per read. After δ, ζ removes the
/// parameter bindings δ left around a copied body when δ changed something, β applies the
/// let-bound lambdas those copies brought in, the Option fusions run again on the reads those
/// bindings hid, and ζ removes the copies they bind.
///
/// β keeps its contract here unchanged ([`reduce::beta`]): it runs after the ζ above, which
/// substitutes a parameter binding `let f = g` to the variable a lambda is bound to, the shape
/// a copied wrapper body (`f(x)`, with the caller's lambda passed for `f`) becomes; it binds
/// each argument once, left to right, before the body, so an effectful or defecting argument
/// keeps its place and count; and the ζ after the fusions removes the parameter bindings β
/// leaves when the argument is a variable or a literal. β runs once and δ does not run again
/// after it, so there is no β↔δ cycle; a lambda bound to a parameter by β itself is left alone.
///
/// δ keeps its contract and is not a different rule here; the only difference is that the module
/// is monomorphic, so a callee with no set type parameters (an effect-polymorphic wrapper before
/// it was copied) is eligible. The [`CoreFns`] map must be rebuilt for the monomorphic function
/// ids, or the reserved bundled functions would become candidates; see the module's
/// "After monomorphisation" section.
///
/// The group [`elementwise`] follows δ, which has copied the operations of a library into the
/// function that chains them. The compile-time evaluation is last, so it also evaluates what the
/// group leaves closed.
pub(crate) fn after_monomorphization(
    m: &mut Module,
    core_fns: &CoreFns,
    options: Options,
    ceval_fuel: u64,
) -> Stats {
    let rules = options.rules;
    let mut stats = fusion::after_monomorphization(m, core_fns, options.laws);
    if !stats.is_empty() && rules.zeta {
        let done = reduce::zeta(m);
        stats.zeta += done.applied;
        stats.deopt += done.deopt;
        check_after(m, done.applied > 0);
    }
    if rules.bounds {
        let done = reduce::bounds(m);
        stats.bounds += done.applied;
        stats.deopt += done.deopt;
        check_after(m, done.applied > 0);
    }
    let spec_ho_applied = if rules.delta {
        let n = spec_ho::run(m);
        stats.spec_ho += n;
        check_after(m, n > 0);
        n
    } else {
        0
    };
    if rules.delta {
        let done = reduce::delta(m, core_fns, false);
        stats.delta += done.applied;
        stats.deopt += done.deopt;
        check_after(m, done.applied > 0);
        let mut expanded = done.applied > 0 || spec_ho_applied > 0;
        if expanded {
            // δ leaves a parameter binding around every value it copies in. ζ removes the
            // copies, so a read δ copied behind them reaches its match or `Option.or`, and the
            // Option fusions run again on what δ exposed (see [`fusion::after_monomorphization`]).
            if rules.zeta {
                let done = reduce::zeta(m);
                stats.zeta += done.applied;
                stats.deopt += done.deopt;
                check_after(m, done.applied > 0);
            }
            // A wrapper body δ copied in calls its parameter; at a call site that parameter is
            // bound to the caller's lambda, and ζ above substituted the binding when the caller
            // passed a variable. β applies that let-bound lambda where the call was (see the
            // stage documentation), before the fusions run again on what it exposes.
            let mut beta_changed = false;
            if rules.beta {
                let done = reduce::beta(m);
                beta_changed = done.applied > 0;
                stats.beta += done.applied;
                stats.deopt += done.deopt;
                check_after(m, done.applied > 0);
            }
            let fused = fusion::after_monomorphization(m, core_fns, options.laws);
            let changed = !fused.is_empty() || beta_changed;
            stats.merge(fused);
            if changed && rules.zeta {
                let done = reduce::zeta(m);
                stats.zeta += done.applied;
                stats.deopt += done.deopt;
                check_after(m, done.applied > 0);
            }
        }
        // After the fusion stage, `Option.or` no longer needs to stay unexpanded as a fusion hook;
        // letting δ expand it eliminates `Some` wrappers around `Map.get`, `Bytes.decode_utf8`, etc.
        if core_fns.values().any(|cf| matches!(cf, CoreFn::OptionOr)) {
            let delta_core_fns: CoreFns = core_fns
                .iter()
                .filter(|(_, cf)| !matches!(cf, CoreFn::OptionOr))
                .map(|(&k, &v)| (k, v))
                .collect();
            let done_opt = reduce::delta(m, &delta_core_fns, false);
            stats.delta += done_opt.applied;
            stats.deopt += done_opt.deopt;
            check_after(m, done_opt.applied > 0);
            expanded |= done_opt.applied > 0;
        }
        if expanded {
            if rules.zeta {
                let z = reduce::zeta(m);
                stats.zeta += z.applied;
                stats.deopt += z.deopt;
                check_after(m, z.applied > 0);
            }
            if rules.iota {
                let i = reduce::iota(m);
                stats.iota += i.applied;
                stats.deopt += i.deopt;
                check_after(m, i.applied > 0);
                if i.applied > 0 {
                    if rules.zeta {
                        let z = reduce::zeta(m);
                        stats.zeta += z.applied;
                        stats.deopt += z.deopt;
                        check_after(m, z.applied > 0);
                    }
                    let i2 = reduce::iota(m);
                    stats.iota += i2.applied;
                    stats.deopt += i2.deopt;
                    check_after(m, i2.applied > 0);
                }
            }
            if rules.zeta {
                let z = reduce::zeta(m);
                stats.zeta += z.applied;
                stats.deopt += z.deopt;
                check_after(m, z.applied > 0);
            }
            if rules.fold {
                let f = reduce::fold(m);
                stats.constant += f.applied;
                stats.deopt += f.deopt;
                check_after(m, f.applied > 0);
            }
            if rules.bounds {
                let b = reduce::bounds(m);
                stats.bounds += b.applied;
                stats.deopt += b.deopt;
                check_after(m, b.applied > 0);
            }
        }
    }
    let done = elementwise::run(m, options);
    stats.merge(done);
    check_after(m, !done.is_empty());
    if rules.zeta && rules.algebra {
        let done = r#loop::licm(m);
        stats.merge(done);
        check_after(m, !done.is_empty());
    }
    stats.ceval += ceval::ceval(m, ceval_fuel);
    check(m);
    stats
}

/// Applies `f` to the body of every function, with the module to allocate locals in.
///
/// A pass takes the body out of the function, so it can allocate locals in the module and rewrite
/// the body without borrowing the function.
pub(super) fn each_body(m: &mut Module, f: &mut impl FnMut(&mut Module, &mut Expr)) {
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        let mut body = std::mem::replace(&mut m.functions[id].body, Expr::Lit(Lit::Unit));
        f(m, &mut body);
        m.functions[id].body = body;
    }
}

/// [`check`] after a pass, if the pass rewrote the module: it is otherwise as the last check saw it.
///
/// The fusion registry calls this after each law it runs, at the points the five direct fusion
/// calls had before the registry.
fn check_after(m: &Module, rewrote: bool) {
    if rewrote {
        check(m);
    }
}

/// Checks that a pass left the module well typed. A failure is a compiler bug: the pass broke its
/// postcondition, not the program.
pub(crate) fn check(m: &Module) {
    #[cfg(debug_assertions)]
    if let Err(errors) = crate::ir::verify(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!(
            "a Core IR optimisation pass produced ill-typed IR (a compiler bug):\n{}",
            lines.join("\n")
        );
    }
    #[cfg(not(debug_assertions))]
    let _ = m;
}

#[cfg(test)]
mod tests {
    use super::{CoreFns, Options, PassStats, RuleStats, Rules, Stats, run_with};
    use crate::ir::Module;

    /// The total is the sum of what each pass returned: a counter belongs to exactly one pass.
    #[test]
    fn merge_adds_each_pass_counter() {
        let mut total = Stats::default();
        assert!(total.is_empty());

        total.merge(Stats {
            option_or: 1,
            array_get_match: 2,
            ..PassStats::default()
        });
        total.merge(PassStats {
            range_fold: 3,
            range_map: 4,
            delta: 5,
            ..PassStats::default()
        });

        assert_eq!(total.option_or, 1);
        assert_eq!(total.array_get_match, 2);
        assert_eq!(total.range_fold, 3);
        assert_eq!(total.range_map, 4);
        assert_eq!(total.delta, 5);
        assert!(!total.is_empty());
    }

    /// Every new reduction counter is part of the total and of `is_empty`.
    #[test]
    fn merge_adds_the_new_reduction_counters() {
        let mut total = Stats::default();
        total.merge(Stats {
            zeta: 1,
            beta: 2,
            eta: 3,
            iota: 4,
            delta: 5,
            constant: 6,
            algebra: 7,
            bounds: 8,
            cse: 9,
            escape: 10,
            sink: 11,
            ..Stats::default()
        });
        assert_eq!(total.zeta, 1);
        assert_eq!(total.beta, 2);
        assert_eq!(total.eta, 3);
        assert_eq!(total.iota, 4);
        assert_eq!(total.delta, 5);
        assert_eq!(total.constant, 6);
        assert_eq!(total.algebra, 7);
        assert_eq!(total.bounds, 8);
        assert_eq!(total.cse, 9);
        assert_eq!(total.escape, 10);
        assert_eq!(total.sink, 11);
        assert!(!total.is_empty());
    }

    /// A run that only fuses reads of bytes changed something, so the fixed-point loop goes on.
    #[test]
    fn a_fused_read_of_a_byte_is_a_rewrite() {
        let mut total = Stats::default();
        for read in [
            Stats {
                bytes_option_or: 1,
                ..Stats::default()
            },
            Stats {
                bytes_get_match: 2,
                ..Stats::default()
            },
        ] {
            assert!(!read.is_empty(), "{read:?}");
            total.merge(read);
        }
        assert_eq!((total.bytes_option_or, total.bytes_get_match), (1, 2));
    }

    /// A deopt is not a rewrite: it does not make a run non-empty and it does not keep the
    /// fixed-point loop going.
    #[test]
    fn a_deopt_is_not_a_rewrite() {
        let stats = Stats {
            deopt: 3,
            ..Stats::default()
        };
        assert!(stats.is_empty());
    }

    /// `RuleStats` reports the two counters a rule fills.
    #[test]
    fn rule_stats_default_is_no_change() {
        assert_eq!(
            RuleStats::default(),
            RuleStats {
                applied: 0,
                deopt: 0
            }
        );
        assert_eq!(RuleStats::applied(4).applied, 4);
        assert_eq!(RuleStats::applied(4).deopt, 0);
    }

    /// `Default` turns every implemented rule on, and leaves only the reserved rules off; `all`
    /// turns every one on and `none` every one off.
    #[test]
    fn the_rule_flags_have_the_default_pipeline() {
        let all = Rules::all();
        assert!(all.zeta && all.beta && all.eta && all.iota && all.rebuild && all.delta);
        assert!(all.fold && all.algebra && all.bounds && all.cse);

        let none = Rules::none();
        assert!(
            !(none.zeta
                || none.beta
                || none.eta
                || none.iota
                || none.rebuild
                || none.delta
                || none.fold
                || none.algebra
                || none.bounds
                || none.cse)
        );

        let default = Rules::default();
        assert!(default.bounds);
        assert!(!default.cse);
        assert_eq!(default, Rules { cse: false, ..all });
        assert_ne!(default, none);
    }

    /// The empty rules do not change the convergence of the pipeline: an empty module takes one
    /// sweep that changes nothing, whether every new rule is on or off.
    #[test]
    fn empty_rules_keep_the_pipeline_at_a_fixed_point() {
        for rules in [Rules::all(), Rules::default()] {
            let mut m = Module::new();
            let stats = run_with(
                &mut m,
                &CoreFns::default(),
                Options {
                    rules,
                    ..Options::default()
                },
            );
            assert!(stats.is_empty(), "{stats:?}");
            assert_eq!(stats.passes, 1, "{stats:?}");
        }
    }

    /// Merging an empty pass changes no counter, so a pass that does nothing is invisible.
    #[test]
    fn merging_an_empty_pass_keeps_the_total() {
        let mut total = Stats {
            option_or: 7,
            ..Stats::default()
        };
        total.merge(Stats::default());
        assert_eq!(
            total,
            Stats {
                option_or: 7,
                ..Stats::default()
            }
        );
    }

    /// `passes` is a count of sweeps, not a change: an empty `Stats` with sweeps in it is empty.
    #[test]
    fn a_sweep_count_is_not_a_change() {
        let stats = Stats {
            passes: 2,
            ..Stats::default()
        };
        assert!(stats.is_empty());
    }

    /// Merging adds the sweeps of both runs, so a total can say how often the pipeline ran.
    #[test]
    fn merge_adds_sweeps() {
        let mut total = Stats {
            passes: 2,
            ..Stats::default()
        };
        total.merge(Stats {
            passes: 3,
            delta: 1,
            ..Stats::default()
        });
        assert_eq!(total.passes, 5);
        assert_eq!(total.delta, 1);
    }
}
