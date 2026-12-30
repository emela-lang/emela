//! δ reduction (definition expansion): replacing a direct call by the callee's body.
//!
//! This is the reduction that the compiler calls inlining. It may make the program larger, so it
//! is the only rule of the kernel that carries a budget. The copy is what later passes need: the
//! aggregates a function builds (a record, a tuple) and the code that consumes them end up in the
//! same function, where the escape analysis of the LIR can see that they do not escape.
//!
//! What is copied is deliberately narrow. A callee must be small, take few parameters, not suspend,
//! not be in a cycle of the call graph, and not be one of the bundled collection
//! functions or a compiler-generated helper. Before monomorphisation a trait function (whose impl
//! monomorphization picks) and a derived impl are left alone too; after it the call is to the
//! chosen impl function and δ judges it like any other. Its body must not catch a failure,
//! install a handler, extend or look up an evidence table, call an operation, or contain a loop.
//! Everything else is left as a call.
//!
//! # Contract
//!
//! ```text
//! Rule ID: delta
//! Theory: δ reduction in the lambda calculus, with a cost model
//! Equation: f v → [v/x]body(f), with fresh locals and the call's type arguments; c → l for a
//!           const `c` whose initializer is the literal `l`
//! Preconditions: a direct call to a function that is small, non-recursive (no path back to itself
//!                in the call graph), not suspending, and whose body has no Escape, With, Handler,
//!                Provide (but the empty table), Use, Op call, Fiber or Loop. After
//!                monomorphisation it does not fail either (see "The two stages"). The call is
//!                not suspending, its arity and type-argument count match the callee's, and
//!                the copy fits the expansion budget. The callee has no set type parameters; the
//!                rule runs before and after monomorphisation (see "The two stages"), and after it
//!                every function satisfies this precondition.
//! Postconditions: the call is the callee's body with fresh locals and the call's type arguments;
//!                 each argument is evaluated once, left to right, into the fresh local of its
//!                 parameter before the body runs. The callee stays in the module. A second run of
//!                 the same stage changes nothing, unless the first one ended at the limit on
//!                 sweeps. A reference to a literal const is that literal.
//! Preserves: evaluation order, effects, failures, suspension points, drop points and evidence. The
//!            arguments are evaluated where they were, once each; the body runs where the call was.
//!            A `Fail` of the callee goes to the innermost `escape` around it, which is the one
//!            that caught the failure of the call. Since the callee has no `with`, no release
//!            order can change.
//! Deopt: a call that is indirect, to an external function, to a const whose initializer is not a
//!        literal, to a compiler-generated helper (a name with `$`), in a cycle, too large, to a
//!        bundled collection function, to a trait function (including a derived impl; before
//!        monomorphisation, where dispatch is still a map), or whose copy would exceed the
//!        expansion budget is left as a call. A reference to a const whose initializer is a
//!        literal is replaced by the literal (see "Consts").
//! Budget: at most [`MAX_PARAMS`] parameters (the evidence table counts), a callee body of at most
//!         [`MAX_CALLEE_NODES`] nodes, and at most [`MAX_EXPANDED_NODES`] nodes per call site. A
//!         site over the per-call budget is abandoned whole, and the same deterministic sweep
//!         abandons it again on the next run. The first stage runs in at most `MAX_DELTA_PASSES`
//!         sweeps of the pipeline.
//! Measures: [`crate::opt::Stats::delta`]; `nbody` (`zero_body`, `get_body`) and `fannkuch` (its
//!           tuple helpers), by bringing the record and tuple that escape only because they cross
//!           a call into one function for the LIR's scalar replacement of aggregates. The stage
//!           after monomorphisation targets an effect-polymorphic wrapper (`apply` in `closures`),
//!           which the WASM backend would otherwise keep as a call.
//! ```
//!
//! # The two stages
//!
//! δ is one rule with one contract, and a build runs it twice.
//!
//! 1. **Before monomorphisation**, in the target-neutral pipeline ([`crate::opt::run_with`]). The
//!    callee is often still generic: a function whose E or R mentions a set type parameter is
//!    rejected by [`is_candidate`], because its evidence and type arguments do not substitute with
//!    [`crate::ir::TypeTable::subst`] alone. Trait calls are still dispatch entries, so a trait
//!    function and a derived impl are rejected too.
//! 2. **After monomorphisation**, on the module [`crate::mono`] produced
//!    ([`crate::opt::after_monomorphization`], called by lowering). Every function is
//!    concrete: ordinary type parameters are zero, set type parameters are empty, and dispatch
//!    has been resolved to the impl function. The same [`is_candidate`] checks therefore accept a
//!    small effect-polymorphic wrapper such as `fn apply(f, x) { f(x) }`, whose call is what a
//!    backend without its own inliner (WASM) would otherwise keep.
//!
//! The equation, the cost model, the budget, the counter and everything the rule preserves are the
//! same in both stages; this is a stage change, not a new rule. What differs is only which callees
//! pass the preconditions. After monomorphisation a trait function's call is a call to a concrete
//! impl function, and δ judges that function by the same size and shape rules as any other; before
//! monomorphisation it is a dispatch entry and is left alone. The call graph counts a trait call as
//! a may-call to every impl, so an impl that calls back through the trait function is on a cycle
//! and is not copied. Functions that suspend, contain `Loop`, `Use`, `With`, operations
//! or evidence are rejected in both stages by the existing [`is_candidate`] and [`forbidden`]
//! checks.
//!
//! The second stage does not copy a function that fails. The rules that remove an `escape` and move
//! the making of an error out of the way ([`mod@super::escape`], [`mod@super::sink`]) run only in
//! the first, so a copy would mostly repeat the code of the failure at every call.
//!
//! The second stage's invariant is that its input is monomorphic and that its [`CoreFns`] map is
//! rebuilt for the output function ids through `Monomorphized::origins`: each output function → the
//! input function it copies → the identity lowering recorded. It runs once, after lowering has
//! checked the module, and does not iterate. An empty or stale map would let δ copy a reserved
//! bundled function (`List.fold`, `List.reverse`, ...) into every caller, which grows every
//! program for no gain.
//!
//! δ runs after the fusions: a fusion recognises the call the source wrote (`List.fold`,
//! `Option.or`), and expanding those functions first would dissolve the pattern.
//!
//! # Consts
//!
//! The plan's δ equation also names a limited expansion of a const, and this rule does only the
//! narrowest one. A const's value is evaluated once, at the first reference, and a reference goes
//! through the function's zero-argument entry point, which is a runtime cell with a guard
//! (`crate::tail::loopify_function` refuses to rewrite a constant for the same reason). Expanding
//! an arbitrary initializer at each use would evaluate it more than once and bypass the guard, so
//! [`is_candidate`] deopts `func.constant` and such a const stays a call.
//!
//! The exception is a const whose initializer is a literal (`const GCB_CR = 1`). Evaluating it
//! cannot raise a defect, cannot refer to the const itself and gives the same value every time, so
//! the cell and its guard are not observable, and a reference to it is replaced by the literal.
//! Every other const, a computed initializer and one that refers to itself included, stays a call.
//! The literal consts are read before the walk: [`crate::opt::each_body`] takes each body out while
//! it is rewritten, so a const's own body is not visible from inside it. The const itself stays in
//! the module. A replaced reference counts in `applied`, the same as an expansion: it is a
//! definition replaced by its body.
//!
//! # Deopt and the module arenas
//!
//! A deopt leaves the call site alone, but it is not guaranteed to leave the module untouched:
//! [`expand`] allocates the fresh locals (and may intern substituted types) as it copies, and a
//! nested expansion can exhaust the budget after some of them exist. A cheap pre-check skips the
//! copy when the callee's body alone does not fit the remaining budget, which covers the common
//! case; see [`expand`]. The leftover entries are unused, deterministic (the same sweep abandons the
//! same site) and invisible to `dump` and `verify`.
//!
//! # Counters
//!
//! The rule fills [`crate::opt::RuleStats`] only; the pipeline adds `applied` to
//! [`crate::opt::Stats::delta`], the counter that was called `inline` before A10/PR-019. A direct
//! call whose callee [`is_candidate`] rejected for a
//! reason a caller can act on (a const whose initializer is not a literal, a `$` helper, a cycle, a body over the size limit, ...),
//! and a candidate call abandoned by the budget or by a malformed arity, are recorded in
//! [`crate::opt::RuleStats::deopt`]. Calls to bundled, external and trait functions are not
//! counted: they are left as calls by design, so counting every `List.fold` call would drown the
//! signal.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::{
    Arm, Assert, AssertCond, Callee, Expr, FiberOp, FnId, KernelOp, Lit, Local, Module, Pat,
    Release, StrPart, TypeId, WithBind,
};
use crate::opt::{CoreFns, RuleStats};

/// The most parameters a callee may take. The evidence table, if there is one, counts.
const MAX_PARAMS: usize = 4;

/// The most nodes a callee's body may have. Small enough that a callsite stays small even when a
/// callee calls another candidate; large enough for a record literal or a short match.
const MAX_CALLEE_NODES: usize = 24;

/// The most nodes one call site may grow to. An expansion that would be larger is abandoned whole,
/// so that a later run of the pipeline (with the same, deterministic budget) abandons it again
/// and the pass is idempotent.
const MAX_EXPANDED_NODES: usize = 128;

/// Limits for inlining a private, non-recursive, loop-containing function whose ONLY call site in
/// the entire module sits inside an enclosing `Expr::Loop` (zero code duplication, unlocks cross-
/// loop bounds elimination, LICM, enum deforestation, and linear array ownership).
const MAX_LOOP_CALLEE_PARAMS: usize = 8;
const MAX_LOOP_CALLEE_NODES: usize = 256;
const MAX_LOOP_EXPANDED_NODES: usize = 512;

/// Maximum body size (in Core IR nodes) for a private, non-recursive, non-failing,
/// non-suspending single-caller helper called inside a loop after monomorphisation (zero code
/// duplication; unlocks loop-local enum/tuple SRA across the helper boundary, e.g. `parse_line`).
const MAX_LOOP_HELPER_NODES: usize = 96;

/// Replaces calls to small, non-recursive functions by copies of their bodies.
///
/// See the module docs for the contract. `core_fns` identifies the bundled functions that the
/// fusions match or that are too costly to copy into every caller; none of them is inlined.
/// `failing` is whether a function that fails may be copied (see "The two stages").
pub(in crate::opt) fn delta(m: &mut Module, core_fns: &CoreFns, failing: bool) -> RuleStats {
    let graph = call_graph(m);
    let cyclic = cyclic_functions(&graph);
    // Treat `ArrayMapRange`'s step closure as a loop context and allow single-caller loop-body
    // helpers once the module is monomorphic (after pre-mono `split_vars` has run and generic
    // functions have been instantiated).
    let monomorphic = is_monomorphic(m);
    let site_counts = count_call_sites(m, monomorphic);
    let reserved = reserved_fns(m);
    let mut candidates: FxHashSet<FnId> = FxHashSet::default();
    let mut loop_candidates: FxHashSet<FnId> = FxHashSet::default();
    for (id, _) in m.functions.iter() {
        if (failing || !m.functions[id].fails) && is_candidate(m, id, core_fns, &cyclic) {
            candidates.insert(id);
        } else if is_single_caller_loop_candidate(
            m,
            id,
            core_fns,
            &cyclic,
            &site_counts,
            &reserved,
            monomorphic,
        ) {
            loop_candidates.insert(id);
        }
    }
    // A call to an external, bundled or trait function is left as a call by design, not because a
    // cost model gave up; counting every `List.fold` call would drown the signal. Any other
    // function that `is_candidate` rejected (a const, a `$` helper, a cycle, a large body, ...) is
    // a deopt a caller can act on.
    let mut rejected: FxHashSet<FnId> = FxHashSet::default();
    for (id, func) in m.functions.iter() {
        if candidates.contains(&id)
            || loop_candidates.contains(&id)
            || func.external.is_some()
            || core_fns.contains_key(&id)
            || m.dispatch.contains_key(&id)
        {
            continue;
        }
        rejected.insert(id);
    }
    let mut changed = 0;
    let mut deopt = 0;
    // Read before the walk: `each_body` takes each body out while it is rewritten, so a const's
    // own body is not visible from inside it.
    let literal_consts: FxHashMap<FnId, Lit> = m
        .functions
        .iter()
        .filter_map(|(id, f)| match &f.body {
            Expr::Lit(lit) if f.constant && f.params.is_empty() => Some((id, lit.clone())),
            _ => None,
        })
        .collect();
    // Rewrite callees before callers so nested single-caller loops (e.g. `attract` -> `velocities`
    // -> `simulate`, or `shift` -> `next` -> `run`) collapse in a single sweep.
    for id in postorder_fns(m, &graph) {
        let mut body = std::mem::replace(&mut m.functions[id].body, Expr::Lit(Lit::Unit));
        rewrite(
            m,
            &mut body,
            &candidates,
            &loop_candidates,
            &rejected,
            &literal_consts,
            &mut changed,
            &mut deopt,
        );
        m.functions[id].body = body;
    }
    RuleStats {
        applied: changed,
        deopt,
    }
}

#[derive(Default, Clone, Copy)]
struct SiteCount {
    direct: usize,
    in_loop: usize,
    as_value: usize,
}

fn is_monomorphic(m: &Module) -> bool {
    m.dispatch.is_empty()
        && m.functions
            .iter()
            .all(|(_, f)| f.type_params == 0 && f.set_params.is_empty() && f.sets.is_none())
}

fn count_call_sites(m: &Module, in_map_range: bool) -> Vec<SiteCount> {
    fn walk(e: &Expr, in_loop: bool, in_map_range: bool, counts: &mut [SiteCount]) {
        match e {
            Expr::Call {
                callee: Callee::Direct { f, .. },
                args,
                ..
            } => {
                let c = &mut counts[index(*f)];
                c.direct += 1;
                if in_loop {
                    c.in_loop += 1;
                }
                for a in args {
                    walk(a, in_loop, in_map_range, counts);
                }
                return;
            }
            Expr::Fn { f, .. } => {
                counts[index(*f)].as_value += 1;
                return;
            }
            Expr::Loop { inits, body, .. } => {
                for init in inits {
                    walk(init, in_loop, in_map_range, counts);
                }
                walk(body, true, in_map_range, counts);
                return;
            }
            Expr::Builtin {
                op: crate::intrinsics::Builtin::ArrayMapRange,
                args,
                ..
            } if in_map_range => {
                for (i, a) in args.iter().enumerate() {
                    walk(a, in_loop || i == 2, in_map_range, counts);
                }
                return;
            }
            _ => {}
        }
        e.for_each_child(&mut |c| walk(c, in_loop, in_map_range, counts));
    }
    let mut counts = vec![SiteCount::default(); m.functions.len()];
    for (_, func) in m.functions.iter() {
        walk(&func.body, false, in_map_range, &mut counts);
    }
    counts
}

fn reserved_fns(m: &Module) -> FxHashSet<FnId> {
    let mut out = FxHashSet::default();
    if let Some(sched) = &m.scheduler {
        out.extend(sched.functions());
    }
    for d in m.error_display.values() {
        if let crate::ir::ErrorDisplay::Impl(f) = *d {
            out.insert(f);
        }
    }
    out
}

fn postorder_fns(m: &Module, graph: &[Vec<usize>]) -> Vec<FnId> {
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut visited = vec![false; ids.len()];
    let mut out = Vec::with_capacity(ids.len());
    let mut stack = Vec::new();
    for start in 0..ids.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        // (node, next edge to visit), matching recursive DFS postorder without recursion.
        stack.push((start, 0usize));
        while let Some((v, next)) = stack.pop() {
            if next < graph[v].len() {
                stack.push((v, next + 1));
                let w = graph[v][next];
                if !visited[w] {
                    visited[w] = true;
                    stack.push((w, 0));
                }
            } else {
                out.push(ids[v]);
            }
        }
    }
    out
}

fn is_single_caller_loop_candidate(
    m: &Module,
    f: FnId,
    core_fns: &CoreFns,
    cyclic: &[bool],
    counts: &[SiteCount],
    reserved: &FxHashSet<FnId>,
    monomorphic: bool,
) -> bool {
    let func = &m.functions[f];
    if func.exported
        || !func.host_exports.is_empty()
        || func.external.is_some()
        || func.constant
        || func.fails
        || func.suspends
        || !func.set_params.is_empty()
        || func.params.len() > MAX_LOOP_CALLEE_PARAMS
        || func.name.contains('$')
        || cyclic[index(f)]
        || core_fns.contains_key(&f)
        || m.dispatch.contains_key(&f)
        || reserved.contains(&f)
    {
        return false;
    }
    let c = counts[index(f)];
    if c.direct != 1 || c.in_loop != 1 || c.as_value != 0 {
        return false;
    }
    let nodes = node_count(&func.body);
    if has_loop(&func.body) {
        !forbidden_except_loop(&func.body) && nodes <= MAX_LOOP_CALLEE_NODES
    } else if monomorphic {
        !forbidden_in_loop_helper(&func.body) && nodes <= MAX_LOOP_HELPER_NODES
    } else {
        false
    }
}

fn has_loop(e: &Expr) -> bool {
    if matches!(e, Expr::Loop { .. }) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= has_loop(c));
    found
}

fn forbidden_except_loop(e: &Expr) -> bool {
    match e {
        Expr::Provide {
            base: None,
            bindings,
        } if bindings.is_empty() => return false,
        Expr::Fail(_)
        | Expr::Escape { .. }
        | Expr::With { .. }
        | Expr::Handler { .. }
        | Expr::Provide { .. }
        | Expr::Use { .. }
        | Expr::Fiber { .. } => return true,
        Expr::Call {
            callee: Callee::Op { .. },
            ..
        } => return true,
        _ => {}
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= forbidden_except_loop(c));
    found
}

/// Like [`forbidden_except_loop`], but permits self-contained `Expr::Escape` (and failures caught
/// inside an `Escape`'s body) in a non-failing post-monomorphization single-caller loop helper.
fn forbidden_in_loop_helper(e: &Expr) -> bool {
    fn walk(e: &Expr, in_escape: bool) -> bool {
        match e {
            Expr::Provide {
                base: None,
                bindings,
            } if bindings.is_empty() => return false,
            Expr::With { .. }
            | Expr::Handler { .. }
            | Expr::Provide { .. }
            | Expr::Use { .. }
            | Expr::Fiber { .. } => return true,
            Expr::Call {
                callee: Callee::Op { .. },
                ..
            } => return true,
            Expr::Fail(inner) => return !in_escape || walk(inner, true),
            Expr::Call {
                callee,
                args,
                fails,
                ..
            } => {
                if *fails && !in_escape {
                    return true;
                }
                if let Callee::Indirect(c) = callee
                    && walk(c, in_escape)
                {
                    return true;
                }
                return args.iter().any(|a| walk(a, in_escape));
            }
            Expr::Escape { body, arms } => {
                if walk(body, true) {
                    return true;
                }
                return arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(|g| walk(g, in_escape))
                        || walk(&arm.body, in_escape)
                });
            }
            Expr::Lambda { body, .. } => return walk(body, false),
            _ => {}
        }
        let mut found = false;
        e.for_each_child(&mut |c| found |= walk(c, in_escape));
        found
    }
    walk(e, false)
}

/// Whether the call to `f` may be copied: the checks that do not depend on the call itself.
fn is_candidate(m: &Module, f: FnId, core_fns: &CoreFns, cyclic: &[bool]) -> bool {
    let func = &m.functions[f];
    if func.external.is_some() || func.constant || func.suspends {
        return false;
    }
    // A function whose E or R still has a set type parameter is generic over effects; its evidence
    // and type arguments do not substitute with `TypeTable::subst` alone.
    if !func.set_params.is_empty() {
        return false;
    }
    if func.params.len() > MAX_PARAMS {
        return false;
    }
    // A compiler-generated function (`X$init`, `X$release`, a lifted local fn `outer$inner`, a
    // `$suspend` copy) is not a function the source wrote. `$` does not occur in Emela names
    // (`Lowerer::ir_name`), and copying these changes the shape handler lowering produces for no
    // gain.
    if func.name.contains('$') {
        return false;
    }
    if cyclic[index(f)] {
        return false;
    }
    // The collection functions are what the range fusion matches, and copying them into every
    // caller would grow the output for no gain.
    if core_fns.contains_key(&f) {
        return false;
    }
    // A trait function's body depends on the impl the type picks, which monomorphization
    // resolves (`Module::dispatch`). That includes the derivable traits (`Show.show`, `Eq.eq`),
    // whose impls are generated per type; copying the body here would copy the generic default.
    if m.dispatch.contains_key(&f) {
        return false;
    }
    if forbidden(&func.body) {
        return false;
    }
    node_count(&func.body) <= MAX_CALLEE_NODES
}

/// Whether `e` has a node the copy cannot reproduce faithfully.
fn forbidden(e: &Expr) -> bool {
    match e {
        // The empty evidence table, which a copy without effects passes to a function value
        // (every function value takes a table): it binds no handler.
        Expr::Provide {
            base: None,
            bindings,
        } if bindings.is_empty() => return false,
        Expr::Escape { .. }
        | Expr::With { .. }
        | Expr::Handler { .. }
        | Expr::Provide { .. }
        | Expr::Use { .. }
        | Expr::Fiber { .. } => return true,
        Expr::Call {
            callee: Callee::Op { .. },
            ..
        } => return true,
        // A `Loop` is a loopified self tail call. Copying it at every call site would duplicate
        // the loop, and an aggregate builder that SRA can help with is not a loop.
        Expr::Loop { .. } => return true,
        _ => {}
    }
    let mut found = false;
    e.for_each_child(&mut |c| found |= forbidden(c));
    found
}

/// The number of expression nodes in `e`.
fn node_count(e: &Expr) -> usize {
    let mut count = 1;
    e.for_each_child(&mut |c| count += node_count(c));
    count
}

/// Rewrites the calls in `e`, children first, and then `e` itself if it is a call to a candidate.
///
/// A direct call whose callee is in `rejected` is counted as a deopt: it reached [`is_candidate`]
/// and was rejected for a reason a caller can act on. A direct call to a bundled, external or trait
/// function, or an indirect call, is not counted; those are left as calls by design. Counting here
/// is one set lookup per call node, and a deopt does not keep the fixed-point loop going.
#[allow(clippy::too_many_arguments)]
fn rewrite(
    m: &mut Module,
    e: &mut Expr,
    candidates: &FxHashSet<FnId>,
    loop_candidates: &FxHashSet<FnId>,
    rejected: &FxHashSet<FnId>,
    literal_consts: &FxHashMap<FnId, Lit>,
    changed: &mut u32,
    deopt: &mut u32,
) {
    crate::tail::for_each_child_mut(e, &mut |c| {
        rewrite(
            m,
            c,
            candidates,
            loop_candidates,
            rejected,
            literal_consts,
            changed,
            deopt,
        )
    });
    // A const whose initializer is a literal: evaluating it cannot raise a defect or refer to
    // itself, and it gives the same value every time, so the guarded cell is not observable and
    // the reference is the literal.
    if let Expr::Call {
        callee: Callee::Direct { f, .. },
        args,
        ..
    } = e
        && args.is_empty()
        && let Some(lit) = literal_consts.get(f)
    {
        *e = Expr::Lit(lit.clone());
        *changed += 1;
        return;
    }
    let Expr::Call {
        callee: Callee::Direct { f, .. },
        suspends,
        ..
    } = e
    else {
        return;
    };
    let is_loop_cand = loop_candidates.contains(f);
    if !candidates.contains(f) && !is_loop_cand {
        if rejected.contains(f) {
            *deopt += 1;
        }
        return;
    }
    if *suspends {
        *deopt += 1;
        return;
    }
    let mut budget = if is_loop_cand {
        MAX_LOOP_EXPANDED_NODES
    } else {
        MAX_EXPANDED_NODES
    };
    let active = if is_loop_cand {
        loop_candidates
    } else {
        candidates
    };
    match expand(m, e, active, candidates, &mut budget) {
        Expansion::Done => *changed += 1,
        Expansion::NotEligible | Expansion::Exhausted => *deopt += 1,
    }
}

/// What [`expand`] decided about a call.
enum Expansion {
    /// The call was replaced.
    Done,
    /// The call is not one to expand (including a malformed one); it stays unchanged.
    NotEligible,
    /// The expansion would exceed the budget; the whole call site is left alone.
    Exhausted,
}

/// Replaces `call` by the body of its callee if it is a call to a candidate.
fn expand(
    m: &mut Module,
    call: &mut Expr,
    top_candidates: &FxHashSet<FnId>,
    nested_candidates: &FxHashSet<FnId>,
    budget: &mut usize,
) -> Expansion {
    let Expr::Call {
        callee: Callee::Direct { f, ty_args },
        args,
        fails: _,
        suspends: false,
    } = call
    else {
        return Expansion::NotEligible;
    };
    let f = *f;
    if !top_candidates.contains(&f)
        || m.functions[f].params.len() != args.len()
        || m.functions[f].type_params != ty_args.len()
    {
        return Expansion::NotEligible;
    }
    // Check the part of the cost that is known before allocating anything. A copy charges one
    // node per body node and then one more per argument, so a body that does not fit on its own
    // cannot fit with the arguments either. Nested expansions can still exhaust the budget after
    // this point; see the module docs about the module arenas.
    if *budget < args.len() + node_count(&m.functions[f].body) {
        return Expansion::Exhausted;
    }
    *budget -= args.len();
    let params = m.functions[f].params.clone();
    let body = m.functions[f].body.clone();
    let mut map = FxHashMap::default();
    let mut vars = Vec::with_capacity(params.len());
    for &p in &params {
        vars.push(copy_local(m, p, ty_args, &mut map));
    }
    let Some(mut body) = copy_expr(m, &body, ty_args, &mut map, nested_candidates, budget) else {
        return Expansion::Exhausted;
    };
    // The arguments are bound left to right before the body: `let p0 = a0; let p1 = a1; body`.
    // A nested expansion can still fail while copying the body. Only now can
    // we move the arguments without losing the original call on deopt.
    for (var, value) in vars.into_iter().zip(std::mem::take(args)).rev() {
        body = Expr::Let {
            var,
            value: Box::new(value),
            body: Box::new(body),
        };
    }
    *call = body;
    Expansion::Done
}

/// The local `old` becomes in a copy: the same hint, its type with `args` substituted.
fn copy_local(
    m: &mut Module,
    old: Local,
    args: &[TypeId],
    map: &mut FxHashMap<Local, Local>,
) -> Local {
    if let Some(&new) = map.get(&old) {
        return new;
    }
    let ty = copy_ty(m, m.locals[old].ty, args);
    let hint = m.locals[old].hint.clone();
    let new = m.local(&hint, ty);
    map.insert(old, new);
    new
}

/// The type `ty` with `args` substituted; unchanged when the callee is not generic.
fn copy_ty(m: &mut Module, ty: TypeId, args: &[TypeId]) -> TypeId {
    if args.is_empty() {
        ty
    } else {
        m.types.subst(ty, args)
    }
}

fn copy_tys(m: &mut Module, tys: &[TypeId], args: &[TypeId]) -> Vec<TypeId> {
    tys.iter().map(|&t| copy_ty(m, t, args)).collect()
}

/// Copies `e` with its locals renamed and its type arguments substituted, expanding the calls to
/// candidates in it. Returns `None` if the copy would exceed `budget`.
fn copy_expr(
    m: &mut Module,
    e: &Expr,
    args: &[TypeId],
    map: &mut FxHashMap<Local, Local>,
    candidates: &FxHashSet<FnId>,
    budget: &mut usize,
) -> Option<Expr> {
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    let mut copied = match e {
        Expr::Lit(lit) => Expr::Lit(lit.clone()),
        Expr::Var(l) => Expr::Var(copy_local(m, *l, args, map)),
        Expr::Fn { f, ty_args } => Expr::Fn {
            f: *f,
            ty_args: copy_tys(m, ty_args, args),
        },
        Expr::Let { var, value, body } => Expr::Let {
            var: copy_local(m, *var, args, map),
            value: Box::new(copy_expr(m, value, args, map, candidates, budget)?),
            body: Box::new(copy_expr(m, body, args, map, candidates, budget)?),
        },
        Expr::Call {
            callee,
            args: call_args,
            fails,
            suspends,
        } => Expr::Call {
            callee: match callee {
                Callee::Direct { f, ty_args } => Callee::Direct {
                    f: *f,
                    ty_args: copy_tys(m, ty_args, args),
                },
                Callee::Indirect(c) => {
                    Callee::Indirect(Box::new(copy_expr(m, c, args, map, candidates, budget)?))
                }
                Callee::Op {
                    handler,
                    effect,
                    op,
                    ty_args,
                } => Callee::Op {
                    handler: Box::new(copy_expr(m, handler, args, map, candidates, budget)?),
                    effect: *effect,
                    op: *op,
                    ty_args: copy_tys(m, ty_args, args),
                },
            },
            args: copy_exprs(m, call_args, args, map, candidates, budget)?,
            fails: *fails,
            suspends: *suspends,
        },
        Expr::Builtin {
            op,
            ty_args,
            args: bs,
        } => Expr::Builtin {
            op: *op,
            ty_args: copy_tys(m, ty_args, args),
            args: copy_exprs(m, bs, args, map, candidates, budget)?,
        },
        Expr::Ctor {
            ctor,
            ty_args,
            args: cs,
        } => Expr::Ctor {
            ctor: *ctor,
            ty_args: copy_tys(m, ty_args, args),
            args: copy_exprs(m, cs, args, map, candidates, budget)?,
        },
        Expr::Field { base, ctor, index } => Expr::Field {
            base: Box::new(copy_expr(m, base, args, map, candidates, budget)?),
            ctor: *ctor,
            index: *index,
        },
        Expr::Tuple(es) => Expr::Tuple(copy_exprs(m, es, args, map, candidates, budget)?),
        Expr::List { elem, elems, tail } => Expr::List {
            elem: copy_ty(m, *elem, args),
            elems: copy_exprs(m, elems, args, map, candidates, budget)?,
            tail: match tail {
                Some(t) => Some(Box::new(copy_expr(m, t, args, map, candidates, budget)?)),
                None => None,
            },
        },
        Expr::If { cond, then, else_ } => Expr::If {
            cond: Box::new(copy_expr(m, cond, args, map, candidates, budget)?),
            then: Box::new(copy_expr(m, then, args, map, candidates, budget)?),
            else_: Box::new(copy_expr(m, else_, args, map, candidates, budget)?),
        },
        Expr::Match { scrutinee, arms } => Expr::Match {
            scrutinee: Box::new(copy_expr(m, scrutinee, args, map, candidates, budget)?),
            arms: copy_arms(m, arms, args, map, candidates, budget)?,
        },
        Expr::Binary { op, ty, lhs, rhs } => Expr::Binary {
            op: *op,
            ty: *ty,
            lhs: Box::new(copy_expr(m, lhs, args, map, candidates, budget)?),
            rhs: Box::new(copy_expr(m, rhs, args, map, candidates, budget)?),
        },
        Expr::Unary { op, ty, operand } => Expr::Unary {
            op: *op,
            ty: *ty,
            operand: Box::new(copy_expr(m, operand, args, map, candidates, budget)?),
        },
        Expr::Lambda {
            params,
            ty,
            body,
            suspends,
        } => Expr::Lambda {
            params: params
                .iter()
                .map(|&p| copy_local(m, p, args, map))
                .collect(),
            ty: copy_ty(m, *ty, args),
            body: Box::new(copy_expr(m, body, args, map, candidates, budget)?),
            suspends: *suspends,
        },
        Expr::Concat(parts) => {
            let mut copied = Vec::with_capacity(parts.len());
            for part in parts {
                copied.push(match part {
                    StrPart::Lit(text) => StrPart::Lit(text.clone()),
                    StrPart::Value(value, ty) => StrPart::Value(
                        copy_expr(m, value, args, map, candidates, budget)?,
                        copy_ty(m, *ty, args),
                    ),
                });
            }
            Expr::Concat(copied)
        }
        Expr::Loop { vars, inits, body } => Expr::Loop {
            vars: vars.iter().map(|&v| copy_local(m, v, args, map)).collect(),
            inits: copy_exprs(m, inits, args, map, candidates, budget)?,
            body: Box::new(copy_expr(m, body, args, map, candidates, budget)?),
        },
        Expr::Recur(es) => Expr::Recur(copy_exprs(m, es, args, map, candidates, budget)?),
        Expr::Assert(a) => {
            Expr::Assert(Box::new(copy_assert(m, a, args, map, candidates, budget)?))
        }
        Expr::Fail(inner) => Expr::Fail(Box::new(copy_expr(
            m, inner, args, map, candidates, budget,
        )?)),
        Expr::Escape { body, arms } => Expr::Escape {
            body: Box::new(copy_expr(m, body, args, map, candidates, budget)?),
            arms: copy_arms(m, arms, args, map, candidates, budget)?,
        },
        Expr::Use { ctx, effect } => Expr::Use {
            ctx: Box::new(copy_expr(m, ctx, args, map, candidates, budget)?),
            effect: *effect,
        },
        Expr::Provide { base, bindings } => Expr::Provide {
            base: match base {
                Some(base) => Some(Box::new(copy_expr(m, base, args, map, candidates, budget)?)),
                None => None,
            },
            bindings: {
                let mut copied = Vec::with_capacity(bindings.len());
                for (effect, value) in bindings {
                    copied.push((*effect, copy_expr(m, value, args, map, candidates, budget)?));
                }
                copied
            },
        },
        Expr::Handler { name, effect, ops } => Expr::Handler {
            name: name.clone(),
            effect: *effect,
            ops: copy_exprs(m, ops, args, map, candidates, budget)?,
        },
        Expr::With { binds, body } => Expr::With {
            binds: {
                let mut copied = Vec::with_capacity(binds.len());
                for bind in binds {
                    copied.push(WithBind {
                        var: copy_local(m, bind.var, args, map),
                        value: copy_expr(m, &bind.value, args, map, candidates, budget)?,
                        release: match &bind.release {
                            Some(release) => Some(Release {
                                handler: release.handler.clone(),
                                body: copy_expr(m, &release.body, args, map, candidates, budget)?,
                                mark: release.mark,
                            }),
                            None => None,
                        },
                    });
                }
                copied
            },
            body: Box::new(copy_expr(m, body, args, map, candidates, budget)?),
        },
        Expr::Fiber { op, args: fs } => Expr::Fiber {
            op: match *op {
                FiberOp::Kernel(KernelOp::Recast { ty }) => FiberOp::Kernel(KernelOp::Recast {
                    ty: copy_ty(m, ty, args),
                }),
                op => op,
            },
            args: copy_exprs(m, fs, args, map, candidates, budget)?,
        },
    };
    if matches!(copied, Expr::Call { .. })
        && matches!(
            expand(m, &mut copied, candidates, candidates, budget),
            Expansion::Exhausted
        )
    {
        return None;
    }
    Some(copied)
}

fn copy_exprs(
    m: &mut Module,
    es: &[Expr],
    args: &[TypeId],
    map: &mut FxHashMap<Local, Local>,
    candidates: &FxHashSet<FnId>,
    budget: &mut usize,
) -> Option<Vec<Expr>> {
    let mut copied = Vec::with_capacity(es.len());
    for e in es {
        copied.push(copy_expr(m, e, args, map, candidates, budget)?);
    }
    Some(copied)
}

fn copy_arms(
    m: &mut Module,
    arms: &[Arm],
    args: &[TypeId],
    map: &mut FxHashMap<Local, Local>,
    candidates: &FxHashSet<FnId>,
    budget: &mut usize,
) -> Option<Vec<Arm>> {
    let mut copied = Vec::with_capacity(arms.len());
    for arm in arms {
        copied.push(Arm {
            pat: copy_pat(m, &arm.pat, args, map),
            guard: match &arm.guard {
                Some(guard) => Some(copy_expr(m, guard, args, map, candidates, budget)?),
                None => None,
            },
            body: copy_expr(m, &arm.body, args, map, candidates, budget)?,
        });
    }
    Some(copied)
}

fn copy_pat(m: &mut Module, p: &Pat, args: &[TypeId], map: &mut FxHashMap<Local, Local>) -> Pat {
    match p {
        Pat::Wild => Pat::Wild,
        Pat::Bind(l) => Pat::Bind(copy_local(m, *l, args, map)),
        Pat::Lit(lit) => Pat::Lit(lit.clone()),
        Pat::Ctor { ctor, fields } => Pat::Ctor {
            ctor: *ctor,
            fields: fields.iter().map(|f| copy_pat(m, f, args, map)).collect(),
        },
        Pat::Tuple(ps) => Pat::Tuple(ps.iter().map(|p| copy_pat(m, p, args, map)).collect()),
        Pat::List { elems, rest } => Pat::List {
            elems: elems.iter().map(|p| copy_pat(m, p, args, map)).collect(),
            rest: rest.as_ref().map(|r| Box::new(copy_pat(m, r, args, map))),
        },
    }
}

fn copy_assert(
    m: &mut Module,
    a: &Assert,
    args: &[TypeId],
    map: &mut FxHashMap<Local, Local>,
    candidates: &FxHashSet<FnId>,
    budget: &mut usize,
) -> Option<Assert> {
    let cond = match &a.cond {
        AssertCond::Compare {
            op,
            op_ty,
            ty,
            lhs,
            rhs,
        } => AssertCond::Compare {
            op: *op,
            op_ty: *op_ty,
            ty: copy_ty(m, *ty, args),
            lhs: copy_expr(m, lhs, args, map, candidates, budget)?,
            rhs: copy_expr(m, rhs, args, map, candidates, budget)?,
        },
        AssertCond::Shown {
            cond,
            op,
            ty,
            lhs,
            rhs,
        } => AssertCond::Shown {
            cond: copy_expr(m, cond, args, map, candidates, budget)?,
            op: *op,
            ty: copy_ty(m, *ty, args),
            lhs: copy_expr(m, lhs, args, map, candidates, budget)?,
            rhs: copy_expr(m, rhs, args, map, candidates, budget)?,
        },
        AssertCond::Bool(cond) => {
            AssertCond::Bool(copy_expr(m, cond, args, map, candidates, budget)?)
        }
    };
    Some(Assert {
        cond,
        text: a.text.clone(),
        location: a.location.clone(),
    })
}

/// The direct calls in every function body, by the index of the caller and the callee.
///
/// A direct call of a trait function is an edge to every impl, as in the shared call graph
/// (`crate::opt::analysis::callgraph`): before monomorphization the type of `Self` picks one. A
/// derived impl has no function id before monomorphization, so it adds no edge.
fn call_graph(m: &Module) -> Vec<Vec<usize>> {
    let mut graph = vec![Vec::new(); m.functions.len()];
    for (id, f) in m.functions.iter() {
        let mut calls = Vec::new();
        collect_calls(m, &f.body, &mut calls);
        calls.sort_unstable();
        calls.dedup();
        graph[index(id)] = calls;
    }
    graph
}

fn collect_calls(m: &Module, e: &Expr, out: &mut Vec<usize>) {
    match e {
        Expr::Call {
            callee: Callee::Direct { f, .. },
            ..
        } => {
            let mut targets = Vec::new();
            crate::opt::analysis::callgraph::direct_targets(m, *f, &mut targets);
            out.extend(targets.into_iter().map(index));
        }
        // A function value called at once is a direct call too, and it may name a trait function.
        Expr::Call {
            callee: Callee::Indirect(callee),
            ..
        } => {
            if let Expr::Fn { f, .. } = callee.as_ref() {
                let mut targets = Vec::new();
                crate::opt::analysis::callgraph::direct_targets(m, *f, &mut targets);
                out.extend(targets.into_iter().map(index));
            }
        }
        _ => {}
    }
    e.for_each_child(&mut |c| collect_calls(m, c, out));
}

/// Which functions are in a cycle of `graph`: a component of more than one function, or a self
/// call. A self tail call for the same instantiation is a `Loop` by then ([`crate::tail`]), so it
/// does not count as a self call.
fn cyclic_functions(graph: &[Vec<usize>]) -> Vec<bool> {
    let n = graph.len();
    let mut order = Vec::with_capacity(n);
    let mut visited = vec![false; n];
    for start in 0..n {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        // (node, next edge to visit), so the postorder is built without recursion.
        let mut stack = vec![(start, 0usize)];
        while let Some((v, next)) = stack.pop() {
            if next < graph[v].len() {
                stack.push((v, next + 1));
                let w = graph[v][next];
                if !visited[w] {
                    visited[w] = true;
                    stack.push((w, 0));
                }
            } else {
                order.push(v);
            }
        }
    }
    let mut reverse = vec![Vec::new(); n];
    for (v, edges) in graph.iter().enumerate() {
        for &w in edges {
            reverse[w].push(v);
        }
    }
    let mut component = vec![usize::MAX; n];
    let mut size = 0;
    for &start in order.iter().rev() {
        if component[start] != usize::MAX {
            continue;
        }
        component[start] = size;
        let mut stack = vec![start];
        while let Some(v) = stack.pop() {
            for &w in &reverse[v] {
                if component[w] == usize::MAX {
                    component[w] = size;
                    stack.push(w);
                }
            }
        }
        size += 1;
    }
    let mut sizes = vec![0usize; size];
    for &c in &component {
        sizes[c] += 1;
    }
    (0..n)
        .map(|v| sizes[component[v]] > 1 || graph[v].contains(&v))
        .collect()
}

fn index(id: FnId) -> usize {
    u32::from(id.into_raw()) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DeriveOp, Derived, Dispatch, Lit};

    /// A module with one function taking `params` `Int`s whose body is built by `body`, and the
    /// id of the function with its parameters.
    fn module_with(
        name: &str,
        params: usize,
        body: impl FnOnce(&mut Module, &[Local]) -> Expr,
    ) -> (Module, FnId) {
        let mut m = Module::new();
        let f = m.declare(name, false);
        let ps: Vec<Local> = (0..params)
            .map(|i| m.local(&format!("p{i}"), TypeId::INT))
            .collect();
        let e = body(&mut m, &ps);
        m.define(f, ps, TypeId::INT, e);
        (m, f)
    }

    fn candidate(m: &Module, f: FnId) -> bool {
        let graph = call_graph(m);
        let cyclic = cyclic_functions(&graph);
        is_candidate(m, f, &CoreFns::default(), &cyclic)
    }

    /// The outer call fits, but copying the inner call leaves no steps for
    /// its expansion. The argument must still be there on a later attempt.
    #[test]
    fn nested_exhaustion_preserves_the_outer_argument() {
        let (mut m, id) = module_with("id", 1, |_, ps| Expr::Var(ps[0]));
        let call = |f, value| Expr::Call {
            callee: Callee::Direct {
                f,
                ty_args: Vec::new(),
            },
            args: vec![value],
            fails: false,
            suspends: false,
        };
        let wrapper = m.declare("wrapper", false);
        let x = m.local("x", TypeId::INT);
        m.define(wrapper, vec![x], TypeId::INT, call(id, Expr::Var(x)));
        let candidates = [id, wrapper].into_iter().collect();
        let mut site = call(wrapper, Expr::Lit(Lit::Int(42)));
        let original = site.clone();
        let mut budget = 3;
        assert!(matches!(
            expand(&mut m, &mut site, &candidates, &candidates, &mut budget),
            Expansion::Exhausted
        ));
        assert_eq!(site, original);
        let mut budget = MAX_EXPANDED_NODES;
        assert!(matches!(
            expand(&mut m, &mut site, &candidates, &candidates, &mut budget),
            Expansion::Done
        ));
        let Expr::Let { value, .. } = site else {
            panic!("expected a binding for the argument");
        };
        assert_eq!(*value, Expr::Lit(Lit::Int(42)));
    }

    #[test]
    fn a_plain_function_is_a_candidate() {
        let (m, f) = module_with("f", 1, |_, ps| Expr::Var(ps[0]));
        assert!(candidate(&m, f));
    }

    #[test]
    fn a_const_is_not_a_candidate() {
        let (mut m, f) = module_with("X", 0, |_, _| Expr::Lit(Lit::Int(1)));
        m.functions[f].constant = true;
        assert!(!candidate(&m, f));
    }

    #[test]
    fn a_derived_impl_is_not_a_candidate() {
        let (mut m, f) = module_with("User: Show.show", 1, |_, _| Expr::Lit(Lit::Unit));
        m.dispatch.insert(
            f,
            Dispatch {
                impls: Vec::new(),
                default: false,
                structural: Vec::new(),
                derived: Some(Derived {
                    op: DeriveOp::Show,
                    enums: Vec::new(),
                }),
            },
        );
        assert!(!candidate(&m, f));
    }

    /// An impl that calls its trait function back may reach itself through dispatch, so it is on a
    /// cycle of the call graph and is not copied.
    #[test]
    fn an_impl_that_calls_its_trait_function_is_not_a_candidate() {
        let mut m = Module::new();
        let trait_fn = m.declare("T.method", false);
        m.define(trait_fn, Vec::new(), TypeId::UNIT, Expr::Lit(Lit::Unit));
        let impl_fn = m.declare("S: T.method", false);
        m.define(
            impl_fn,
            Vec::new(),
            TypeId::UNIT,
            Expr::Call {
                callee: Callee::Direct {
                    f: trait_fn,
                    ty_args: Vec::new(),
                },
                args: Vec::new(),
                fails: false,
                suspends: false,
            },
        );
        m.dispatch.insert(
            trait_fn,
            Dispatch {
                impls: vec![(TypeId::UNIT, impl_fn)],
                default: false,
                structural: Vec::new(),
                derived: None,
            },
        );
        assert!(!candidate(&m, impl_fn));
    }

    #[test]
    fn a_suspending_function_is_not_a_candidate() {
        let (mut m, f) = module_with("f", 0, |_, _| Expr::Lit(Lit::Unit));
        m.functions[f].suspends = true;
        assert!(!candidate(&m, f));
    }

    #[test]
    fn a_function_with_too_many_parameters_is_not_a_candidate() {
        let (m, f) = module_with("f", MAX_PARAMS + 1, |_, _| Expr::Lit(Lit::Unit));
        assert!(!candidate(&m, f));
    }

    #[test]
    fn a_body_with_a_handler_is_not_a_candidate() {
        let (m, f) = module_with("f", 0, |_, _| Expr::Escape {
            body: Box::new(Expr::Lit(Lit::Unit)),
            arms: Vec::new(),
        });
        assert!(!candidate(&m, f));
    }

    #[test]
    fn a_loop_is_not_a_candidate() {
        let (m, f) = module_with("f", 0, |m, _| {
            let v = m.local("v", TypeId::INT);
            Expr::Loop {
                vars: vec![v],
                inits: vec![Expr::Lit(Lit::Int(0))],
                body: Box::new(Expr::Var(v)),
            }
        });
        assert!(!candidate(&m, f));
    }

    #[test]
    fn a_compiler_generated_helper_is_not_a_candidate() {
        let (m, f) = module_with("Type$init", 0, |_, _| Expr::Lit(Lit::Unit));
        assert!(!candidate(&m, f));
    }

    fn count_direct_calls(e: &Expr, target: FnId) -> usize {
        let mut n = usize::from(matches!(
            e,
            Expr::Call {
                callee: Callee::Direct { f, .. },
                ..
            } if *f == target
        ));
        e.for_each_child(&mut |c| n += count_direct_calls(c, target));
        n
    }

    /// Builds a module with a failing `parse_one`, a private non-failing helper `helper` (>
    /// `MAX_CALLEE_NODES`, no inner loop, containing a self-contained `Expr::Escape` calling
    /// `parse_one`), and `main` calling `helper` once inside an `Expr::Loop`.
    fn loop_helper_with_escape_module(extra_generic: bool) -> (Module, FnId, FnId) {
        use crate::ir::{BinOp, EnumDef, OpTy, VariantDef};
        let mut m = Module::new();
        let err_id = m.add_enum(EnumDef {
            name: "ParseErr".to_owned(),
            params: 0,
            variants: vec![VariantDef::unit("ParseErr")],
            error: true,
            external: false,
        });
        let err_ctor = crate::ir::CtorRef {
            enum_id: err_id,
            variant: 0,
        };

        let parse_one = m.declare("parse_one", false);
        let px = m.local("px", TypeId::INT);
        m.functions[parse_one].fails = true;
        m.define(
            parse_one,
            vec![px],
            TypeId::INT,
            Expr::If {
                cond: Box::new(Expr::Binary {
                    op: BinOp::Lt,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(px)),
                    rhs: Box::new(Expr::Lit(Lit::Int(0))),
                }),
                then: Box::new(Expr::Fail(Box::new(Expr::Ctor {
                    ctor: err_ctor,
                    ty_args: Vec::new(),
                    args: Vec::new(),
                }))),
                else_: Box::new(Expr::Var(px)),
            },
        );

        let helper = m.declare("helper", false);
        let hx = m.local("hx", TypeId::INT);
        let a = m.local("a", TypeId::INT);
        let b = m.local("b", TypeId::INT);
        let escaped_call = |arg: Expr| Expr::Escape {
            body: Box::new(Expr::Call {
                callee: Callee::Direct {
                    f: parse_one,
                    ty_args: Vec::new(),
                },
                args: vec![arg],
                fails: true,
                suspends: false,
            }),
            arms: vec![Arm {
                pat: Pat::Wild,
                guard: None,
                body: Expr::Lit(Lit::Int(0)),
            }],
        };
        // Body size > MAX_CALLEE_NODES (24) and <= MAX_LOOP_HELPER_NODES (96), no inner loop.
        let mut sum = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(a)),
            rhs: Box::new(Expr::Var(b)),
        };
        for k in 1..=8 {
            sum = Expr::Binary {
                op: BinOp::Add,
                ty: OpTy::Int,
                lhs: Box::new(sum),
                rhs: Box::new(Expr::Lit(Lit::Int(k))),
            };
        }
        let helper_body = Expr::Let {
            var: a,
            value: Box::new(escaped_call(Expr::Var(hx))),
            body: Box::new(Expr::Let {
                var: b,
                value: Box::new(escaped_call(Expr::Binary {
                    op: BinOp::Add,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(hx)),
                    rhs: Box::new(Expr::Lit(Lit::Int(1))),
                })),
                body: Box::new(sum),
            }),
        };
        assert!(node_count(&helper_body) > MAX_CALLEE_NODES);
        assert!(node_count(&helper_body) <= MAX_LOOP_HELPER_NODES);
        m.define(helper, vec![hx], TypeId::INT, helper_body);

        let main = m.declare("main", true);
        let i = m.local("i", TypeId::INT);
        let acc = m.local("acc", TypeId::INT);
        let next_acc = Expr::Binary {
            op: BinOp::Add,
            ty: OpTy::Int,
            lhs: Box::new(Expr::Var(acc)),
            rhs: Box::new(Expr::Call {
                callee: Callee::Direct {
                    f: helper,
                    ty_args: Vec::new(),
                },
                args: vec![Expr::Var(i)],
                fails: false,
                suspends: false,
            }),
        };
        let loop_body = Expr::If {
            cond: Box::new(Expr::Binary {
                op: BinOp::Le,
                ty: OpTy::Int,
                lhs: Box::new(Expr::Var(i)),
                rhs: Box::new(Expr::Lit(Lit::Int(0))),
            }),
            then: Box::new(Expr::Var(acc)),
            else_: Box::new(Expr::Recur(vec![
                Expr::Binary {
                    op: BinOp::Sub,
                    ty: OpTy::Int,
                    lhs: Box::new(Expr::Var(i)),
                    rhs: Box::new(Expr::Lit(Lit::Int(1))),
                },
                next_acc,
            ])),
        };
        m.define(
            main,
            Vec::new(),
            TypeId::INT,
            Expr::Loop {
                vars: vec![i, acc],
                inits: vec![Expr::Lit(Lit::Int(10)), Expr::Lit(Lit::Int(0))],
                body: Box::new(loop_body),
            },
        );

        if extra_generic {
            let gen_fn = m.declare("id_generic", false);
            m.functions[gen_fn].type_params = 1;
            let p_ty = m.types.intern(crate::ir::Type::Param(0));
            let gp = m.local("gp", p_ty);
            m.define(gen_fn, vec![gp], p_ty, Expr::Var(gp));
        }

        (m, helper, main)
    }

    #[test]
    fn post_mono_single_caller_loop_helper_with_escape_is_inlined() {
        let (mut m, helper, main) = loop_helper_with_escape_module(false);
        assert!(is_monomorphic(&m));
        let stats = delta(&mut m, &CoreFns::default(), false);
        assert_eq!(stats.applied, 1, "{stats:?}");
        assert_eq!(count_direct_calls(&m.functions[main].body, helper), 0);
        crate::verify(&m).expect("inlined loop helper must verify");
        crate::verify_monomorphic(&m).expect("inlined loop helper must stay monomorphic");
        // Idempotent on a second sweep.
        let again = delta(&mut m, &CoreFns::default(), false);
        assert_eq!(again.applied, 0, "{again:?}");
    }

    #[test]
    fn pre_mono_single_caller_loop_helper_is_not_inlined() {
        let (mut m, helper, main) = loop_helper_with_escape_module(true);
        assert!(!is_monomorphic(&m));
        let stats = delta(&mut m, &CoreFns::default(), false);
        assert_eq!(stats.applied, 0, "{stats:?}");
        assert_eq!(count_direct_calls(&m.functions[main].body, helper), 1);
    }

    #[test]
    fn post_mono_loop_helper_rejects_multi_caller_and_with_and_oversize() {
        use crate::ir::{BinOp, OpTy};

        // 1. Called twice inside a loop -> not single-caller -> rejected.
        let (mut m, helper, main) = loop_helper_with_escape_module(false);
        let extra_call = Expr::Call {
            callee: Callee::Direct {
                f: helper,
                ty_args: Vec::new(),
            },
            args: vec![Expr::Lit(Lit::Int(5))],
            fails: false,
            suspends: false,
        };
        let old_body = std::mem::replace(&mut m.functions[main].body, Expr::Lit(Lit::Unit));
        let tmp = m.local("tmp", TypeId::INT);
        m.functions[main].body = Expr::Let {
            var: tmp,
            value: Box::new(extra_call),
            body: Box::new(old_body),
        };
        let stats = delta(&mut m, &CoreFns::default(), false);
        assert_eq!(stats.applied, 0, "multi-caller helper must not inline");
        assert_eq!(count_direct_calls(&m.functions[main].body, helper), 2);

        // 2. Helper containing `Expr::With` -> rejected even post-mono.
        let (mut m, helper, main) = loop_helper_with_escape_module(false);
        let wv = m.local("w", TypeId::INT);
        let prev = std::mem::replace(&mut m.functions[helper].body, Expr::Lit(Lit::Unit));
        m.functions[helper].body = Expr::With {
            binds: vec![WithBind {
                var: wv,
                value: Expr::Lit(Lit::Int(1)),
                release: None,
            }],
            body: Box::new(prev),
        };
        let stats = delta(&mut m, &CoreFns::default(), false);
        assert_eq!(stats.applied, 0, "helper with `with` must not inline");
        assert_eq!(count_direct_calls(&m.functions[main].body, helper), 1);

        // 3. Helper larger than `MAX_LOOP_HELPER_NODES` -> rejected.
        let (mut m, helper, main) = loop_helper_with_escape_module(false);
        let mut big = std::mem::replace(&mut m.functions[helper].body, Expr::Lit(Lit::Unit));
        while node_count(&big) <= MAX_LOOP_HELPER_NODES {
            big = Expr::Binary {
                op: BinOp::Add,
                ty: OpTy::Int,
                lhs: Box::new(big),
                rhs: Box::new(Expr::Lit(Lit::Int(1))),
            };
        }
        m.functions[helper].body = big;
        let stats = delta(&mut m, &CoreFns::default(), false);
        assert_eq!(stats.applied, 0, "oversize loop helper must not inline");
        assert_eq!(count_direct_calls(&m.functions[main].body, helper), 1);
    }

    /// `postorder_fns` uses an explicit stack so a deep linear call chain cannot overflow the
    /// call stack, while still returning callees before callers in exact DFS postorder.
    #[test]
    fn postorder_fns_handles_deep_call_chain_without_stack_overflow() {
        const DEPTH: usize = 20_000;
        let mut m = Module::new();
        let ids: Vec<FnId> = (0..DEPTH)
            .map(|i| m.declare(&format!("f{i}"), false))
            .collect();
        let mut graph = vec![Vec::new(); DEPTH];
        for (i, edges) in graph.iter_mut().enumerate().take(DEPTH - 1) {
            edges.push(i + 1);
        }
        let order = postorder_fns(&m, &graph);
        assert_eq!(order.len(), DEPTH);
        let expected: Vec<FnId> = ids.into_iter().rev().collect();
        assert_eq!(order, expected);
    }
}
