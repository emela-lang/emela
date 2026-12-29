//! The fusion laws: the registry, the per-law flags and the per-sweep budget.
//!
//! Fusion replaces a call of a bundled library function with the operation the call stands for
//! (plan §2.2). It is not deforestation of user functions: a law matches a call of a core function
//! [lowering recorded](crate::opt::CoreFn), by identity. The laws are data: [`laws`] returns the
//! [`Law`] descriptors in pipeline order, each with the contract of plan §3.4, so the order, the
//! contract and the run are one table instead of five separate calls. The bodies are in the
//! `option`, `list` and `string` submodules, beside the table, so that a law's contract and its
//! code are one entry and one function.
//!
//! # Registry order
//!
//! [`laws`] lists the implemented laws in the order the pipeline runs them, and then the reserved
//! laws where they will be inserted. [`run`] iterates that table, so the registry order *is* the
//! pipeline order; the order is fixed because
//!
//! - `option_or` and `array_get_match` match the same `Array.get` and do not overlap, and so do
//!   `bytes_option_or` and `bytes_get_match` with `Bytes.get`;
//! - `map_map`, `fold_map` and `filter_map` build the call (`List.map(xs, λx. g(f x))`,
//!   `List.fold(xs, init, λa, x. g(a, f x))`) that `range_fold` and `range_map` fuse next, so they
//!   come before the range laws and a range pipeline is fused completely in one sweep;
//! - `array_map_map` and `array_fold_map` (D4/PR-031) build `Array.map`/`Array.fold` calls, so they
//!   come before `array_fold` and `array_map`, which turn such a call into a loop;
//! - `array_filter` matches a `List.filter` between two conversions, before anything rewrites it;
//! - `range_fold` and `range_map_array` remove a range in a different consumer;
//! - `range_map_array` must run before `range_map`, which would otherwise rewrite the
//!   `List.map` inside the `Array.from_list` that the array fusion is looking for.
//!
//! A reserved law has no body, so its position does not affect the pipeline yet; it is the place
//! its body will take when the builtin it needs exists.
//!
//! # Flags
//!
//! [`Laws`] has one flag per law. A law whose flag is off is skipped entirely: it does not
//! rewrite, does not run the verifier and contributes nothing to [`Stats`] — no change counter and
//! no [`Stats::deopt`]. [`Laws::default`] turns on every implemented law: the laws that were
//! opt-in when they were added (`string_concat`, D5/PR-032; the three pipeline laws `map_map`,
//! `fold_map` and `filter_map`, D3/PR-030; and the two array pipeline laws `array_map_map` and
//! `array_fold_map`, D4/PR-031) have run on the corpus and the differential tests since, so the
//! default pipeline runs them too. Only the reserved `array_pipeline` is off, and it has no
//! body, so it never runs whatever its flag says. [`Laws::none`] turns every law off;
//! [`Laws::all`] turns every flag on, including the reserved law's, which still never runs.
//!
//! # Budget
//!
//! [`MAX_FUSIONS_PER_SWEEP`] caps the number of applications of all fusion laws in one sweep.
//! When the applications of the sweep reach the cap, [`run`] stops and every remaining law is
//! declined, which adds one to [`Stats::deopt`] per law. A deopt is not a rewrite, so it does not
//! keep the fixed-point loop going. The cap is per sweep: the next sweep gets the whole budget
//! again.
//!
//! The cap is enforced between laws, because a law body is atomic here; a law that is stopped by
//! the budget is one deopt, not one per site. The constant is far above what the corpus needs, so
//! it never fires in a default run: it is a guard against a law that matches more sites than
//! expected, and the budget tests call [`run_with_budget`] with a small cap to show that it stops
//! the sweep. The count of a law that overshoots the cap within its own body is the full count of
//! that law; the next law is the first one the cap stops.

use crate::ir::Module;
use crate::opt::{CoreFns, PassStats, Stats};

use law::Stage;

mod array;
mod compose;
mod forward;
mod law;
mod list;
mod option;
mod string;

pub use compose::MAX_COMPOSED_NODES;
pub(super) use compose::array_compose;
pub use law::{Law, LawId};

/// What one law changed in one sweep: the sites it rewrote and the counters it filled.
///
/// It is here, not in [`law`], because the bodies of the laws return it and the registry in
/// [`law`] names the bodies.
#[derive(Default)]
struct LawRun {
    /// Sites the law rewrote. A law that only declines sites reports zero.
    applied: u32,
    /// The counters of the pass, of which the law fills its own (and, once a law deopts, its
    /// `deopt`).
    stats: PassStats,
}

/// The most fusion applications one sweep may make, across all laws.
///
/// The cap is a guard, like `MAX_PASSES` in [`crate::opt`]: the corpus stays far below it, and a run
/// that reaches it would mean a law matches sites it should have declined. A sweep that reaches it
/// stops and counts each remaining law as a deopt (see the module documentation).
pub const MAX_FUSIONS_PER_SWEEP: u32 = 4096;

/// The fusion laws in pipeline order, for tests, reports and documentation.
///
/// A reserved law has [`Law::implemented`] false; it is listed so that its id and its contract
/// exist before its body does, and it is never run.
pub fn laws() -> &'static [Law] {
    law::LAWS
}

/// Which fusion laws [`run`] may run, one flag per law.
///
/// A law whose flag is off is skipped: it rewrites nothing, is not verified and adds nothing to
/// [`Stats`], not even a deopt. The reserved law ([`LawId::ArrayPipeline`]) has no body, so its
/// flag has no effect until the internal builtin it builds exists.
///
/// [`Laws::default`] turns on every implemented law (the laws that were opt-in when they were
/// added have run on the corpus and the differential tests since); only the reserved
/// `array_pipeline` is off, and it has no body. [`Laws::none`] turns every law off;
/// [`Laws::all`] turns every flag on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Laws {
    /// `Option.or(Array.get(a, i), d)` to `ArrayGetOr`.
    pub option_or: bool,
    /// `match Array.get(a, i) { … }` to a bounds test and a load.
    pub array_get_match: bool,
    /// `Option.or(Bytes.get(b, i), d)` to `BytesGetOr`.
    pub bytes_option_or: bool,
    /// `match Bytes.get(b, i) { … }` to a `match` on a `BytesGetOr`.
    pub bytes_get_match: bool,
    /// `List.map(List.map(xs, f), g)` to one traversal (D3/PR-030).
    pub map_map: bool,
    /// `List.fold(List.map(xs, f), init, g)` to one traversal (D3/PR-030).
    pub fold_map: bool,
    /// `List.map(List.filter(xs, p), f)` to one traversal (D3/PR-030).
    pub filter_map: bool,
    /// `List.fold(List.filter(xs, p), init, g)` to one traversal.
    pub fold_filter: bool,
    /// `List.filter(List.map(xs, f), p)` to one traversal.
    pub map_filter: bool,
    /// `Array.map(Array.map(a, f), g)` to one traversal (D4/PR-031).
    pub array_map_map: bool,
    /// `Array.fold(Array.map(a, f), init, g)` to one traversal (D4/PR-031).
    pub array_fold_map: bool,
    /// `Array.from_list(List.filter(Array.to_list(a), p))` to a loop over the positions of `a`.
    pub array_filter: bool,
    /// `Array.fold(a, init, f)` to a loop over the positions of `a`.
    pub array_fold: bool,
    /// `Array.map(a, f)` for a pure `f` to `ArrayMapRange`.
    pub array_map: bool,
    /// `List.fold(List.range(lo, hi), …)` to a loop over a counter.
    pub range_fold: bool,
    /// `Array.from_list(List.map(List.range(…), f))` to `ArrayMapRange`.
    pub range_map_array: bool,
    /// `List.map(List.range(lo, hi), f)` to a loop over a counter.
    pub range_map: bool,
    /// An `Array` pipeline over a range. Reserved (D4/PR-031): off in [`Laws::default`], and
    /// it has no body, so it never runs whatever its flag says.
    pub array_pipeline: bool,
    /// A chain of string concatenations to one allocation (D5/PR-032).
    pub string_concat: bool,
    /// A loop over an array and the loop that reads the array to one loop. It runs after
    /// monomorphisation ([`crate::opt::elementwise`]), not in [`run`].
    pub array_compose: bool,
}

impl Laws {
    /// Every flag on, including the reserved laws (which have no body and never run).
    pub const fn all() -> Self {
        Self {
            option_or: true,
            array_get_match: true,
            bytes_option_or: true,
            bytes_get_match: true,
            map_map: true,
            fold_map: true,
            filter_map: true,
            fold_filter: true,
            map_filter: true,
            array_map_map: true,
            array_fold_map: true,
            array_filter: true,
            array_fold: true,
            array_map: true,
            range_fold: true,
            range_map_array: true,
            range_map: true,
            array_pipeline: true,
            string_concat: true,
            array_compose: true,
        }
    }

    /// Every flag off: [`run`] rewrites nothing and reports nothing.
    pub const fn none() -> Self {
        Self {
            option_or: false,
            array_get_match: false,
            bytes_option_or: false,
            bytes_get_match: false,
            map_map: false,
            fold_map: false,
            filter_map: false,
            fold_filter: false,
            map_filter: false,
            array_map_map: false,
            array_fold_map: false,
            array_filter: false,
            array_fold: false,
            array_map: false,
            range_fold: false,
            range_map_array: false,
            range_map: false,
            array_pipeline: false,
            string_concat: false,
            array_compose: false,
        }
    }

    /// Whether `id` is turned on. A reserved law can be on and still never run.
    pub const fn is_enabled(self, id: LawId) -> bool {
        match id {
            LawId::OptionOr => self.option_or,
            LawId::ArrayGetMatch => self.array_get_match,
            LawId::BytesOptionOr => self.bytes_option_or,
            LawId::BytesGetMatch => self.bytes_get_match,
            LawId::MapMap => self.map_map,
            LawId::FoldMap => self.fold_map,
            LawId::FilterMap => self.filter_map,
            LawId::FoldFilter => self.fold_filter,
            LawId::MapFilter => self.map_filter,
            LawId::ArrayMapMap => self.array_map_map,
            LawId::ArrayFoldMap => self.array_fold_map,
            LawId::ArrayFilter => self.array_filter,
            LawId::ArrayFold => self.array_fold,
            LawId::ArrayMap => self.array_map,
            LawId::RangeFold => self.range_fold,
            LawId::RangeMapArray => self.range_map_array,
            LawId::RangeMap => self.range_map,
            LawId::ArrayPipeline => self.array_pipeline,
            LawId::StringConcat => self.string_concat,
            LawId::ArrayCompose => self.array_compose,
        }
    }
}

impl Default for Laws {
    /// Every implemented law on. The laws that were opt-in when they were added (`string_concat`,
    /// the D3/PR-030 pipeline laws and the D4/PR-031 array laws) have run on the corpus and the
    /// differential tests since, so the default pipeline runs them too. The reserved law has no
    /// body and never runs.
    fn default() -> Self {
        Self {
            array_pipeline: false,
            ..Self::all()
        }
    }
}

/// Runs the enabled fusion laws on `m`, in the registry order, and adds what they changed to
/// `stats`. Returns how many sites the laws rewrote.
///
/// A disabled law is skipped and contributes nothing; a reserved law is never run. The module is
/// verified after each law that rewrote it, at the points the direct calls had before the registry.
/// The applications of the sweep are capped by [`MAX_FUSIONS_PER_SWEEP`]; [`run_with_budget`] takes
/// the cap as an argument.
pub fn run(m: &mut Module, core_fns: &CoreFns, laws: Laws, stats: &mut Stats) -> u32 {
    run_with_budget(m, core_fns, laws, stats, MAX_FUSIONS_PER_SWEEP)
}

/// Runs forwarding and the laws `option_or`, `array_get_match`, `bytes_option_or`,
/// `bytes_get_match` and `array_map` once more, for the stage after monomorphisation.
/// `array_get_match`, `option_or` and `array_map` decline a type parameter as the element, which
/// may be instantiated with a type without representation; the element type of a generic
/// function is concrete only there, so a read they declined before monomorphisation fuses here.
/// The byte laws need no such check (a byte is an `Int`), but they match the same forwarded
/// shapes. Forwarding runs first because handler resolution, the monomorphic copies and δ (see
/// [`crate::opt::after_monomorphization`], which calls this stage again after δ) can put a read
/// behind a binding or a parameter binding that the sweeps before monomorphisation never saw.
///
/// Every step keeps its own contract at this stage: forwarding moves a single read to the first
/// non-inert evaluation after its binding, and each law re-checks its preconditions, `has_repr`
/// included, on the monomorphic types (a type parameter is gone there; `()` and `Never` still
/// deopt). Running the stage twice around δ is therefore two applications of the same contracts,
/// not a new rule; the second run matches only what δ copied in, as a fused shape is not one of
/// the shapes the laws match.
pub(super) fn after_monomorphization(m: &mut Module, core_fns: &CoreFns, laws: Laws) -> Stats {
    let mut stats = Stats::default();
    if laws.option_or || laws.array_get_match || laws.bytes_option_or || laws.bytes_get_match {
        let mut forwarded = 0;
        crate::opt::each_body(m, &mut |_, e| forwarded += forward::forward(e, core_fns));
        stats.forward += forwarded;
    }
    if laws.option_or {
        stats.merge(option::option_or(m, core_fns).stats);
        super::check(m);
    }
    if laws.array_get_match {
        let done = option::array_get_match(m, core_fns);
        stats.merge(done.stats);
        super::check_after(m, done.applied > 0);
    }
    if laws.bytes_option_or {
        stats.merge(option::bytes_option_or(m, core_fns).stats);
        super::check(m);
    }
    if laws.bytes_get_match {
        stats.merge(option::bytes_get_match(m, core_fns).stats);
        super::check(m);
    }
    if laws.array_map {
        let done = array::map(m, core_fns);
        stats.merge(done.stats);
        super::check_after(m, done.applied > 0);
    }
    stats
}

/// [`run`] with an explicit cap on the applications of one sweep.
///
/// The budget tests use a small cap to show that reaching it stops the sweep: each enabled law the
/// cap stops adds one to [`Stats::deopt`], and the laws that already ran are kept. A budget of
/// zero runs no law, whatever the flags say.
pub fn run_with_budget(
    m: &mut Module,
    core_fns: &CoreFns,
    laws: Laws,
    stats: &mut Stats,
    budget: u32,
) -> u32 {
    let mut applied = 0;
    if budget > 0 {
        let mut forwarded = 0;
        crate::opt::each_body(m, &mut |_, e| forwarded += forward::forward(e, core_fns));
        applied += forwarded;
        stats.forward += forwarded;
        super::check_after(m, forwarded > 0);
    }
    // What `list::pipeline_summaries` answered for the first pipeline law. The others read it too,
    // until a law rewrites the module.
    let mut summaries = None;
    for law in self::laws() {
        // The others are reserved, or laws of the stage after monomorphisation.
        if !law.in_sweeps() || !laws.is_enabled(law.id) {
            continue;
        }
        if applied >= budget {
            stats.deopt += 1;
            continue;
        }
        let done = match law.stage {
            Stage::Sweep(body) => body(m, core_fns),
            Stage::Pipeline(body) => {
                match summaries.get_or_insert_with(|| list::pipeline_summaries(m, core_fns)) {
                    Some(summaries) => body(m, core_fns, summaries),
                    None => LawRun::default(),
                }
            }
            Stage::Monomorphic | Stage::Reserved => continue,
        };
        if done.applied > 0 {
            summaries = None;
        }
        applied += done.applied;
        stats.merge(done.stats);
        super::check_after(m, done.applied > 0);
    }
    applied
}
