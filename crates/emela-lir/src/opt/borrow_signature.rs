//! Borrow inference: which parameters a function may receive without taking the caller's
//! reference, written as a calling-convention fact on the function.
//!
//! [`insert_borrow_signature`] runs at [`Stage::StateMachines`], after the state machines have made
//! every suspension edge explicit and before [`crate::heap::insert_rc`] inserts `dup` and `drop`. It
//! reads the B6 borrow facts ([`crate::opt::analysis::borrow`]) and writes
//! [`Function::borrowed`](crate::ir::Function::borrowed); reference counting and its balance check
//! then treat those parameters as borrowed instead of owned.
//!
//! This slice (C2a) only carries the signature through the ownership rules. C2b wires it into
//! [`crate::to_heap_with`] behind [`LirRules::borrow`](crate::opt::LirRules::borrow), which is on
//! by default since M3.
//!
//! # Contract
//!
//! ```text
//! Rule ID: borrow-inference/calling-convention
//! Theory: Perceus reference counting with borrowed parameters. A parameter is borrowed when the
//!         callee only reads the value: it never takes the reference, so the caller may keep it
//!         and need not `dup` the argument. The B6 borrow facts prove that this is safe, but they
//!         are only a necessary condition: a borrow also has to pay for itself. A borrowed
//!         parameter saves the callee one drop and makes every caller keep its reference across
//!         the call and drop it afterwards. It removes work in the callee when the callee reads
//!         a counted view out of the parameter (directly, or through other views) and does not
//!         consume that view, because the owned convention would give the view its own
//!         `dup`/`drop` pair. It removes work at a call site when the caller passes a value it
//!         does not own (one of its counted views, or one of its own borrowed parameters), because
//!         the owned convention would make that caller `dup` the argument for the call. The second
//!         reason counts only when the callee reads no counted view out of the parameter at all:
//!         a callee that consumes every view it reads (stores, returns, or passes it at an owned
//!         position) is one where the owned convention lets Perceus reuse the parameter's cell in
//!         place, which outweighs a caller's `dup`. A position with a view that starts a loop is
//!         cleared as well: the loop owns its variables and may write them in place, which a
//!         reference kept by the caller would turn into a copy. Any other position only moves a
//!         drop and is cleared.
//! Equation: keep a borrowed position  ⇒  no counted view whose base chain reaches the parameter is
//!         an init of a loop, and either some such view is consumed by no use under the tentative
//!         signatures, or there is no such view and some direct call passes, at that position, a
//!         counted view of the caller or a parameter the caller does not own under the tentative
//!         signatures.
//! Preconditions: the module is at Stage::StateMachines; the borrow analysis answers `Known`; the
//!         function has a body, is not exported, its value is never taken (no `FnRef`, no
//!         `MakeClosure` of it), and it is not the environment slot of a lifted function.
//! Postconditions: Function::borrowed is parallel to Function::params and is a subset of the B6
//!         facts; it is empty unless some parameter is borrowed.
//!         `heap::rc::borrowed_param` answers `true` for the marked positions, `heap::rc::Bases`
//!         keeps them (unless a frame saves them), `value_uses` borrows the matching arguments of
//!         direct calls, and `rc_check` counts their initial reference as zero. The rule runs to
//!         a fixpoint: clearing a position can make a caller's view consumed at that call site and
//!         so clear the caller's position too. It terminates because every round clears at least
//!         one `true` slot and no slot is ever set again.
//! Preserves: evaluation order, effects, failures, defect landings, suspension points and the
//!         variables a frame saves. The pass changes no statement; it only writes the signature.
//!         The narrowing is sound by construction: it only clears borrowed positions, so reference
//!         counting sees a subset of the signatures the B6 facts justify, and the owned convention
//!         that replaces a cleared position is balanced by `rc_check`.
//! Deopt: `Unknown` borrow facts leave every signature empty. Exported functions and functions
//!         whose value is taken keep the owned convention, because an indirect or host caller
//!         passes owned arguments. A parameter position passed a counted argument at a call that
//!         may suspend keeps the owned convention, because the caller's suspension frame was
//!         built before this pass and does not save an argument the call does not consume. A
//!         position with views that are all consumed keeps the owned convention, because the
//!         borrow removes no counting work and the owned parameter can be reused in place. A
//!         position with a view that starts a loop keeps it whatever the other views do. A
//!         position with no view that every caller passes an owned value keeps the owned
//!         convention, because the borrow removes no `dup` at any call site. An external function
//!         has no body and no signature.
//! Budget: one borrow analysis of the module, one walk of every value to find the functions whose
//!         value is taken, one walk of every statement for the calls that may suspend, and the C2
//!         fixpoint. Each fixpoint round walks the statements of every function once to collect
//!         the call sites that justify a position and once more for the functions with a borrowed
//!         position, and clears at least one slot, so there are at most as many rounds as borrowed
//!         slots.
//! Measures: the signature is a fact, not a rewrite. [`BorrowReport`] counts the functions and
//!         parameter slots of the final narrowed signature, and the call-site positions that
//!         reference counting now borrows (the `dup`s it can remove);
//!         `Stats::{borrow_functions, borrow_params, borrow_args}` carry them.
//! ```
//!
//! # Soundness conditions
//!
//! The counting pass and the balance check rely on all of these together; a violation makes the
//! signature unsound even when the analysis itself said "borrowed":
//!
//! - **The callee never drops a borrowed parameter.** Reference counting leaves it out of the
//!   function's owned set (the counting pass), so it only gets a `dup` when something inside the
//!   callee consumes it. B6 proves that no use of the parameter consumes it.
//! - **The caller never `dup`s a borrowed argument.** [`crate::heap::rc::value_uses`] reports the matching
//!   position of a direct call as a borrow. The caller still releases its own reference when it is
//!   done with the value, as for any other value it owns.
//! - **An address-taken or exported function keeps the owned convention.** A function whose value
//!   is taken (a `FnRef`, or a `MakeClosure` record) may be called through
//!   [`Callee::Indirect`](crate::ir::Callee::Indirect), and the indirect caller passes owned
//!   arguments because the signature is not visible at that call. Exported functions are called by
//!   the host and the entry with owned arguments, and the runtime calls the error `show` functions
//!   of [`Module::error_shows`](crate::ir::Module::error_shows) with an owned error. All are forced
//!   to `false`.
//! - **A frame-saved borrowed parameter is `dup`'d and owned.** A suspension frame may keep the
//!   value after the call returned suspended, and the caller may release its reference then. When
//!   a frame saves a borrowed parameter, reference counting inserts a `dup` at the start of the
//!   function and drops the parameter like any other owned variable, and
//!   [`crate::heap::rc::Bases`] no longer treats views of it as borrowed. The environment parameter of a
//!   lifted function has always had this treatment ([`crate::heap::rc::owned_borrowed`]).
//! - **A counted argument of a suspending call is not borrowed.** The caller's frame is made before
//!   borrow inference, when every call consumes its arguments, so it does not save them. A borrowed
//!   argument has to outlive the call, so the frame would have to save it. Such a position keeps
//!   the owned convention, and the call consumes the argument as before. This is so for an argument
//!   that the caller borrows itself too.
//! - **`Array.set` keeps its array argument owned.** The runtime writes the array in place when the
//!   actual count is one, so a borrowed last reference would let the callee mutate the caller's
//!   array. B6 refuses to mark the array argument of `Array.set` borrowed, so the signature never
//!   does. (`insert_borrow_signature` itself does not special-case it; it trusts the analysis,
//!   which does.)
//! - **The environment argument stays borrowed.** The first argument of a direct call of a lifted
//!   function is its closure record; the caller keeps it alive for the call. The environment slot
//!   is left out of the signature (it is handled by [`Function::env`](crate::ir::Function::env))
//!   so that a reader cannot confuse the two mechanisms.

//! # End-to-end contract (C2b)
//!
//! With [`LirRules::borrow`](crate::opt::LirRules::borrow) on, [`crate::to_heap_with_options`] runs
//! this pass between the state machines and [`crate::heap::insert_rc`]. The resulting program is
//! balanced:
//!
//! - the caller does not `dup` a borrowed argument; it still owns and drops its own reference when
//!   it no longer needs the value;
//! - the callee does not drop a borrowed parameter; if something inside the callee consumes it
//!   (a view is consumed, or a forced-owned callee takes it), the counting pass `dup`s first;
//! - the verifier's balance check ([`crate::heap::rc_check`]) counts a borrowed parameter as starting
//!   with zero references, accepts a reference-less read of it, and still checks each use;
//! - the guards above keep the convention sound: an address-taken or exported function, a runtime
//!   `show` function, and a frame-saved parameter are owned; `Array.set` keeps its array owned.
//!
//! The flag is on by default since M3. The counters ([`BorrowReport`]) are facts about the calling
//! convention, not a rewrite; the observable effect is the call-site `dup`s that reference
//! counting no longer emits.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::{
    Callee, FnId, Function, LabelId, Module, Operand, SeqId, Stage, Stmt, StmtId, SwitchOn, Term,
    Value, VarId,
};
use crate::opt::analysis::borrow;

/// What [`insert_borrow_signature`] wrote: how many functions and parameter slots got a borrowed
/// signature, and how many direct-call positions reference counting now treats as borrowed.
///
/// `args` counts counted variables passed at marked positions (excluding the environment argument
/// of a lifted call), so it is the number of call-site `dup`s the flag can remove when the argument
/// stays live. It is a fact about the calling convention, not a rewrite of the Heap IR.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BorrowReport {
    /// Functions that got a non-empty signature (at least one `true`).
    pub functions: u32,
    /// Borrowed parameter slots written across those functions.
    pub params: u32,
    /// Direct-call argument positions that are borrowed because of a signature.
    pub args: u32,
}

impl BorrowReport {
    /// The report as the counters of [`crate::opt::Stats`].
    pub(crate) fn into_stats(self) -> crate::opt::Stats {
        crate::opt::Stats {
            borrow_functions: self.functions,
            borrow_params: self.params,
            borrow_args: self.args,
            ..crate::opt::Stats::default()
        }
    }
}

/// Writes each function's borrowed-parameter signature from the B6 borrow facts.
///
/// The module must be at [`Stage::StateMachines`]. The signature is
/// [`Function::borrowed`](crate::ir::Function::borrowed), parallel to
/// [`Function::params`](crate::ir::Function::params): `true` at a position means the caller keeps
/// its reference for the call and the callee must not drop it (see the module documentation for the
/// soundness conditions).
///
/// A function whose signature has no `true` gets an empty vector, which means the owned calling
/// convention. The facts are then narrowed: a position whose counted views are all consumed saves
/// no reference counting work and is cleared, to a fixpoint (C2). The pass is idempotent: a second
/// run recomputes the same facts from the analysis (which does not read the signature) and writes
/// the same vectors.
///
/// Returns what it wrote ([`BorrowReport`]); the report is not a rewrite count.
pub fn insert_borrow_signature(m: &mut Module) -> BorrowReport {
    insert_borrow_signature_with(m, false)
}

/// [`insert_borrow_signature`], for a build that runs [`crate::opt::reuse`] if `reuse`. A parameter
/// whose cell a constructor of the callee could write into then stays owned: a borrowed one would
/// keep its cell in use, and every constructor would allocate.
pub(crate) fn insert_borrow_signature_with(m: &mut Module, reuse: bool) -> BorrowReport {
    assert_eq!(
        m.stage,
        Stage::StateMachines,
        "borrow inference runs after the state machines are made and before reference counting"
    );
    // `Unknown` is the top of the analysis lattice and is not a negative fact: leave every function
    // with the owned convention.
    let Some(facts) = borrow::analyze(m).known() else {
        return BorrowReport::default();
    };
    let taken = functions_taken_as_values(m);
    let host_called: FxHashSet<FnId> = m.error_shows.iter().map(|&(_, f)| f).collect();
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut signatures: FxHashMap<FnId, Vec<bool>> = FxHashMap::default();
    for &id in &ids {
        let f = &m.functions[id];
        let Some(from_analysis) = facts.borrowed_params.get(&id) else {
            continue;
        };
        // An external function has no body to prove anything about, and a bodyless function cannot
        // have been a `Known` answer anyway.
        if f.body.is_none() {
            continue;
        }
        let mut borrowed = from_analysis.clone();
        borrowed.resize(f.params.len(), false);
        // The environment is borrowed according to `f.env`; keep it out of the signature so that
        // there is one mechanism per slot.
        if f.env.is_some()
            && let Some(first) = borrowed.first_mut()
        {
            *first = false;
        }
        // The host, the entry and indirect callers pass owned arguments.
        if f.exported || taken.contains(&id) || host_called.contains(&id) {
            borrowed.fill(false);
        }
        if reuse && borrowed.contains(&true) {
            let reusable = crate::opt::reuse::reusable_params(&m.core, f);
            for (slot, p) in borrowed.iter_mut().zip(&f.params) {
                *slot &= !reusable.contains(p);
            }
        }
        if borrowed.contains(&true) {
            let bases = view_bases(f);
            for init in loop_inits(f) {
                for (slot, &p) in borrowed.iter_mut().zip(&f.params) {
                    *slot &= !reaches_base(&bases, init, p);
                }
            }
        }
        signatures.insert(id, borrowed);
    }
    clear_borrows_at_suspending_calls(m, &mut signatures);
    clear_borrows_that_save_nothing(m, &ids, &mut signatures);
    let mut report = BorrowReport::default();
    for id in ids {
        let Some(borrowed) = signatures.get(&id) else {
            continue;
        };
        if borrowed.contains(&true) {
            report.functions += 1;
            report.params += borrowed.iter().filter(|&&b| b).count() as u32;
            m.functions[id].borrowed = borrowed.clone();
        } else {
            m.functions[id].borrowed.clear();
        }
    }
    report.args = borrowed_args(m);
    infer_borrowed_loop_vars(m, reuse);
    report
}

/// Identifies read-only traversal loop variables (`Function::borrowed_loop_vars`): counted loop
/// parameters whose initial value stays alive across the loop and whose every `recur` argument
/// stays within the same immutable object graph (a view chain rooted at the loop variable or its
/// initial value).
fn infer_borrowed_loop_vars(m: &mut Module, reuse: bool) {
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        let found = {
            let f = &m.functions[id];
            if f.body.is_none() || f.suspends {
                continue;
            }
            find_borrowed_loop_vars(m, f, reuse)
        };
        m.functions[id].borrowed_loop_vars = found;
    }
}

fn find_borrowed_loop_vars(m: &Module, f: &Function, reuse: bool) -> FxHashSet<VarId> {
    let mut borrowed_vars = FxHashSet::default();
    let Some(root_body) = f.body else {
        return borrowed_vars;
    };
    let has_counted_loop_init = f.stmts.iter().any(|(_, s)| {
        matches!(
            s,
            Stmt::Loop { vars, inits, .. }
                if vars.iter().zip(inits).any(|(&v, init)| {
                    crate::heap::rc::counted(f, v)
                        && matches!(init, Operand::Var(u) if crate::heap::rc::counted(f, *u))
                })
        )
    });
    if !has_counted_loop_init {
        return borrowed_vars;
    }
    let views = view_bases(f);
    let borrowed_params: FxHashSet<VarId> = f
        .params
        .iter()
        .copied()
        .filter(|&p| crate::heap::rc::borrowed_param(f, p))
        .collect();
    // Compute exact post-loop liveness for each loop's counted init variables in O(n) via
    // structured backward liveness (avoiding O(n^2) suffix-set cloning and properly excluding
    // variables defined inside an outer loop or rebound by its loop variables from its back-edge).
    let live_inits = loop_inits_live_after(f, root_body);
    // Process loops in source order (outer loops before inner loops) so an inner loop sees
    // whether an outer loop variable was marked borrowed.
    let mut loops = Vec::new();
    collect_loop_order(f, root_body, &mut loops);
    for stmt_id in loops {
        let Stmt::Loop {
            vars, inits, body, ..
        } = &f.stmts[stmt_id]
        else {
            continue;
        };
        let live_after = live_inits.get(&stmt_id);
        for (i, (&v, init_op)) in vars.iter().zip(inits).enumerate() {
            if !crate::heap::rc::counted(f, v) {
                continue;
            }
            let Operand::Var(init) = *init_op else {
                continue;
            };
            if !crate::heap::rc::counted(f, init) {
                continue;
            }
            let init_is_borrowed = borrowed_params
                .iter()
                .chain(borrowed_vars.iter())
                .any(|&b| reaches_base(&views, init, b));
            // The init must either own a reference itself (not a view) or trace back to a
            // borrowed parameter / already-borrowed outer loop variable.
            let init_ok = !views.contains_key(&init) || init_is_borrowed;
            if !init_ok {
                continue;
            }
            // Cost model: only borrow when `init` stays alive after the loop (or is already
            // borrowed), so we never turn a single-pass destructive walk into two traversals.
            if !init_is_borrowed && !live_after.is_some_and(|s| s.contains(&init)) {
                continue;
            }
            if loop_var_can_borrow(m, f, *body, v, init, i, &views, reuse) {
                borrowed_vars.insert(v);
            }
        }
    }
    borrowed_vars
}

/// Summary of a [`Stmt::Loop`] collected in Pass 1 of linear-time backward liveness.
struct LoopSummary {
    /// Free variables of the loop body live on entry (excluding the loop's own `vars` and all
    /// variables defined inside the body).
    head: FxHashSet<VarId>,
    /// Whether control inside the loop body can reach a `Term::Yield` out of the loop.
    reaches_yield: bool,
    /// Enclosing block labels that the loop body can exit to via `Term::Break`.
    breaks_out: FxHashSet<LabelId>,
}

struct Pass1Result {
    live: FxHashSet<VarId>,
    reaches_yield: bool,
    breaks_out: FxHashSet<LabelId>,
}

/// Pass 1 of O(n) structured backward liveness: computes each loop's free live-in set and exit
/// shape in a single reverse walk without fixpoint iteration or per-statement set cloning.
fn analyze_loops(f: &Function, root: SeqId) -> FxHashMap<StmtId, LoopSummary> {
    struct Pass1<'a> {
        f: &'a Function,
        block_after: FxHashMap<LabelId, FxHashSet<VarId>>,
        summaries: FxHashMap<StmtId, LoopSummary>,
    }

    impl Pass1<'_> {
        fn seq(&mut self, seq_id: SeqId, yield_live: &FxHashSet<VarId>) -> Pass1Result {
            let seq = &self.f.seqs[seq_id];
            let (mut live, mut reaches_yield, mut breaks_out) = match &seq.term {
                Term::Yield(_) => (yield_live.clone(), true, FxHashSet::default()),
                Term::Break { label, .. } => {
                    let mut breaks = FxHashSet::default();
                    breaks.insert(*label);
                    (
                        self.block_after.get(label).cloned().unwrap_or_default(),
                        false,
                        breaks,
                    )
                }
                Term::Recur(_)
                | Term::Return(_)
                | Term::Fail(_)
                | Term::Defect(..)
                | Term::Unwind
                | Term::Unreachable => (FxHashSet::default(), false, FxHashSet::default()),
            };
            for x in crate::heap::rc::term_uses(self.f, &seq.term) {
                live.insert(x);
            }
            let empty = FxHashSet::default();
            for &sid in seq.stmts.iter().rev() {
                let stmt = &self.f.stmts[sid];
                for d in stmt.defs() {
                    live.remove(&d);
                }
                match stmt {
                    Stmt::Let {
                        value, on_defect, ..
                    } => {
                        if let Value::Call {
                            on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                            ..
                        }
                        | Value::Fiber {
                            on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                            ..
                        } = value
                        {
                            let mut h = self.seq(*body, &empty);
                            h.live.remove(error);
                            live.extend(h.live);
                            breaks_out.extend(h.breaks_out);
                        }
                        if let Some(d) = on_defect {
                            let h = self.seq(*d, &empty);
                            live.extend(h.live);
                            breaks_out.extend(h.breaks_out);
                        }
                        value.for_each_var(|v| {
                            live.insert(v);
                        });
                    }
                    Stmt::If {
                        cond, then, else_, ..
                    } => {
                        let a = self.seq(*then, &live);
                        let b = self.seq(*else_, &live);
                        live = a.live;
                        live.extend(b.live);
                        if let Operand::Var(v) = cond {
                            live.insert(*v);
                        }
                        reaches_yield = (a.reaches_yield || b.reaches_yield) && reaches_yield;
                        breaks_out.extend(a.breaks_out);
                        breaks_out.extend(b.breaks_out);
                    }
                    Stmt::Switch {
                        on, cases, default, ..
                    } => {
                        let mut combined = FxHashSet::default();
                        let mut arm_yields = false;
                        for c in cases {
                            let r = self.seq(c.body, &live);
                            combined.extend(r.live);
                            arm_yields |= r.reaches_yield;
                            breaks_out.extend(r.breaks_out);
                        }
                        if let Some(d) = default {
                            let r = self.seq(*d, &live);
                            combined.extend(r.live);
                            arm_yields |= r.reaches_yield;
                            breaks_out.extend(r.breaks_out);
                        }
                        let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
                        combined.insert(*v);
                        live = combined;
                        reaches_yield = arm_yields && reaches_yield;
                    }
                    Stmt::Block { label, body, .. } => {
                        self.block_after.insert(*label, live.clone());
                        let mut r = self.seq(*body, &live);
                        self.block_after.remove(label);
                        let broke_here = r.breaks_out.remove(label);
                        live = r.live;
                        reaches_yield = (r.reaches_yield || broke_here) && reaches_yield;
                        breaks_out.extend(r.breaks_out);
                    }
                    Stmt::Loop {
                        vars, inits, body, ..
                    } => {
                        let mut r = self.seq(*body, &live);
                        for v in vars {
                            r.live.remove(v);
                        }
                        self.summaries.insert(
                            sid,
                            LoopSummary {
                                head: r.live.clone(),
                                reaches_yield: r.reaches_yield,
                                breaks_out: r.breaks_out.clone(),
                            },
                        );
                        live = r.live;
                        for o in inits {
                            if let Operand::Var(v) = o {
                                live.insert(*v);
                            }
                        }
                        reaches_yield = r.reaches_yield && reaches_yield;
                        breaks_out.extend(r.breaks_out);
                    }
                    Stmt::Protect { body, cleanup, .. } => {
                        let c = self.seq(*cleanup, &live);
                        let b = self.seq(*body, &c.live);
                        live = b.live;
                        live.extend(c.live);
                        reaches_yield = b.reaches_yield && c.reaches_yield && reaches_yield;
                        breaks_out.extend(b.breaks_out);
                        breaks_out.extend(c.breaks_out);
                    }
                    Stmt::Dup(v) | Stmt::Drop(v) => {
                        live.insert(*v);
                    }
                }
            }
            Pass1Result {
                live,
                reaches_yield,
                breaks_out,
            }
        }
    }

    let mut pass = Pass1 {
        f,
        block_after: FxHashMap::default(),
        summaries: FxHashMap::default(),
    };
    let empty = FxHashSet::default();
    let _ = pass.seq(root, &empty);
    pass.summaries
}

/// Computes the exact back-edge live set (`head`) for `Stmt::Loop` `sid` in Pass 2.
fn loop_back_edge_live(
    summaries: &FxHashMap<StmtId, LoopSummary>,
    block_after: &FxHashMap<LabelId, FxHashSet<VarId>>,
    sid: StmtId,
    vars: &[VarId],
    after: &FxHashSet<VarId>,
) -> FxHashSet<VarId> {
    let Some(summary) = summaries.get(&sid) else {
        return FxHashSet::default();
    };
    let mut head = summary.head.clone();
    if summary.reaches_yield {
        head.extend(after.iter().copied());
    }
    for lbl in &summary.breaks_out {
        if let Some(b_after) = block_after.get(lbl) {
            head.extend(b_after.iter().copied());
        }
    }
    for v in vars {
        head.remove(v);
    }
    head
}

/// For every `Stmt::Loop` in `f`, returns the subset of its `inits` variables that remain live
/// after that loop exits (including across enclosing loop back-edges, but never leaking variables
/// defined inside an outer loop or rebound by an outer loop's own `vars`).
fn loop_inits_live_after(f: &Function, root: SeqId) -> FxHashMap<StmtId, FxHashSet<VarId>> {
    struct Walk<'a> {
        f: &'a Function,
        summaries: FxHashMap<StmtId, LoopSummary>,
        block_after: FxHashMap<LabelId, FxHashSet<VarId>>,
        live_inits: FxHashMap<StmtId, FxHashSet<VarId>>,
    }

    impl Walk<'_> {
        fn seq(
            &mut self,
            seq_id: SeqId,
            yield_live: &FxHashSet<VarId>,
            loop_live: &FxHashSet<VarId>,
        ) -> FxHashSet<VarId> {
            let seq = &self.f.seqs[seq_id];
            let mut live = match &seq.term {
                Term::Yield(_) => yield_live.clone(),
                Term::Recur(_) => loop_live.clone(),
                Term::Break { label, .. } => {
                    self.block_after.get(label).cloned().unwrap_or_default()
                }
                Term::Return(_)
                | Term::Fail(_)
                | Term::Defect(..)
                | Term::Unwind
                | Term::Unreachable => FxHashSet::default(),
            };
            for x in crate::heap::rc::term_uses(self.f, &seq.term) {
                live.insert(x);
            }
            let empty = FxHashSet::default();
            for &sid in seq.stmts.iter().rev() {
                let stmt = &self.f.stmts[sid];
                for d in stmt.defs() {
                    live.remove(&d);
                }
                match stmt {
                    Stmt::Let {
                        value, on_defect, ..
                    } => {
                        if let Value::Call {
                            on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                            ..
                        }
                        | Value::Fiber {
                            on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                            ..
                        } = value
                        {
                            let mut h = self.seq(*body, &empty, loop_live);
                            h.remove(error);
                            live.extend(h);
                        }
                        if let Some(d) = on_defect {
                            live.extend(self.seq(*d, &empty, loop_live));
                        }
                        value.for_each_var(|v| {
                            live.insert(v);
                        });
                    }
                    Stmt::If {
                        cond, then, else_, ..
                    } => {
                        let mut a = self.seq(*then, &live, loop_live);
                        a.extend(self.seq(*else_, &live, loop_live));
                        if let Operand::Var(v) = cond {
                            a.insert(*v);
                        }
                        live = a;
                    }
                    Stmt::Switch {
                        on, cases, default, ..
                    } => {
                        let mut combined = FxHashSet::default();
                        for c in cases {
                            combined.extend(self.seq(c.body, &live, loop_live));
                        }
                        if let Some(d) = default {
                            combined.extend(self.seq(*d, &live, loop_live));
                        }
                        let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
                        combined.insert(*v);
                        live = combined;
                    }
                    Stmt::Block { label, body, .. } => {
                        self.block_after.insert(*label, live.clone());
                        live = self.seq(*body, &live, loop_live);
                        self.block_after.remove(label);
                    }
                    Stmt::Loop {
                        vars, inits, body, ..
                    } => {
                        let kept: FxHashSet<VarId> = inits
                            .iter()
                            .filter_map(|o| match o {
                                Operand::Var(v) if live.contains(v) => Some(*v),
                                _ => None,
                            })
                            .collect();
                        if !kept.is_empty() {
                            self.live_inits.insert(sid, kept);
                        }
                        let head = loop_back_edge_live(
                            &self.summaries,
                            &self.block_after,
                            sid,
                            vars,
                            &live,
                        );
                        let mut l = self.seq(*body, &live, &head);
                        for v in vars {
                            l.remove(v);
                        }
                        for o in inits {
                            if let Operand::Var(v) = o {
                                l.insert(*v);
                            }
                        }
                        live = l;
                    }
                    Stmt::Protect { body, cleanup, .. } => {
                        let c = self.seq(*cleanup, &live, loop_live);
                        let mut b = self.seq(*body, &c, loop_live);
                        b.extend(c);
                        live = b;
                    }
                    Stmt::Dup(v) | Stmt::Drop(v) => {
                        live.insert(*v);
                    }
                }
            }
            live
        }
    }

    let summaries = analyze_loops(f, root);
    let mut walk = Walk {
        f,
        summaries,
        block_after: FxHashMap::default(),
        live_inits: FxHashMap::default(),
    };
    let empty = FxHashSet::default();
    let _ = walk.seq(root, &empty, &empty);
    walk.live_inits
}

/// Collects every `Stmt::Loop` in pre-order (outer loops before inner loops).
fn collect_loop_order(f: &Function, seq_id: SeqId, out: &mut Vec<StmtId>) {
    for &sid in &f.seqs[seq_id].stmts {
        match &f.stmts[sid] {
            Stmt::Loop { body, .. } => {
                out.push(sid);
                collect_loop_order(f, *body, out);
            }
            Stmt::If { then, else_, .. } => {
                collect_loop_order(f, *then, out);
                collect_loop_order(f, *else_, out);
            }
            Stmt::Switch { cases, default, .. } => {
                for c in cases {
                    collect_loop_order(f, c.body, out);
                }
                if let Some(d) = default {
                    collect_loop_order(f, *d, out);
                }
            }
            Stmt::Block { body, .. } => collect_loop_order(f, *body, out),
            Stmt::Let {
                value, on_defect, ..
            } => {
                if let Some(d) = on_defect {
                    collect_loop_order(f, *d, out);
                }
                if let Value::Call {
                    on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
                    ..
                }
                | Value::Fiber {
                    on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
                    ..
                } = value
                {
                    collect_loop_order(f, *body, out);
                }
            }
            Stmt::Protect { body, cleanup, .. } => {
                collect_loop_order(f, *body, out);
                collect_loop_order(f, *cleanup, out);
            }
            Stmt::Dup(_) | Stmt::Drop(_) => {}
        }
    }
}

fn same_type_head(core: &emela_core::Module, a: emela_core::TypeId, b: emela_core::TypeId) -> bool {
    use emela_core::Type;
    match (core.ty(a), core.ty(b)) {
        (Type::Enum(x, _), Type::Enum(y, _)) => x == y,
        (Type::List(_), Type::List(_)) => true,
        (Type::Tuple(x), Type::Tuple(y)) => x.len() == y.len(),
        _ => a == b,
    }
}

#[allow(clippy::too_many_arguments)]
fn loop_var_can_borrow(
    m: &Module,
    f: &Function,
    body: crate::ir::SeqId,
    v: VarId,
    init: VarId,
    slot: usize,
    views: &FxHashMap<VarId, VarId>,
    reuse: bool,
) -> bool {
    struct Check<'a> {
        m: &'a Module,
        f: &'a Function,
        v: VarId,
        init: VarId,
        slot: usize,
        views: &'a FxHashMap<VarId, VarId>,
        reuse: bool,
        ok: bool,
        saw_view_recur: bool,
    }
    impl Check<'_> {
        fn walk(&mut self, seq_id: crate::ir::SeqId, in_nested_loop: bool) {
            if !self.ok {
                return;
            }
            let seq = &self.f.seqs[seq_id];
            for &sid in &seq.stmts {
                if !self.ok {
                    return;
                }
                let stmt = &self.f.stmts[sid];
                match stmt {
                    Stmt::Let {
                        dst,
                        value,
                        on_defect,
                        on_suspend,
                        ..
                    } => {
                        if on_suspend.is_some() {
                            self.ok = false;
                            return;
                        }
                        // Do not steal Perceus reuse when the loop body constructs a value of the
                        // same type head as `v` (e.g. `List.reverse` / `List.map`).
                        if self.reuse
                            && let Some(d) = dst
                            && matches!(
                                value,
                                Value::Make { .. } | Value::Tuple(_) | Value::List { .. }
                            )
                            && same_type_head(
                                &self.m.core,
                                self.f.vars[*d].ty,
                                self.f.vars[self.v].ty,
                            )
                        {
                            self.ok = false;
                            return;
                        }
                        crate::heap::rc::value_uses(self.m, self.f, value, &mut |x, mode| {
                            if mode == crate::heap::rc::Mode::Consume
                                && (x == self.v || x == self.init)
                            {
                                self.ok = false;
                            }
                        });
                        if let Some(d) = on_defect {
                            self.walk(*d, in_nested_loop);
                        }
                        if let Value::Call {
                            on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
                            ..
                        }
                        | Value::Fiber {
                            on_fail: Some(crate::ir::OnFail::Handle { body, .. }),
                            ..
                        } = value
                        {
                            self.walk(*body, in_nested_loop);
                        }
                    }
                    Stmt::If { then, else_, .. } => {
                        self.walk(*then, in_nested_loop);
                        self.walk(*else_, in_nested_loop);
                    }
                    Stmt::Switch { cases, default, .. } => {
                        for c in cases {
                            self.walk(c.body, in_nested_loop);
                        }
                        if let Some(d) = default {
                            self.walk(*d, in_nested_loop);
                        }
                    }
                    Stmt::Block { body, .. } => self.walk(*body, in_nested_loop),
                    Stmt::Loop { inits, body, .. } => {
                        for o in inits {
                            if let Operand::Var(x) = o
                                && (*x == self.v || *x == self.init)
                            {
                                self.ok = false;
                                return;
                            }
                        }
                        self.walk(*body, true);
                    }
                    Stmt::Dup(_) | Stmt::Drop(_) | Stmt::Protect { .. } => {}
                }
            }
            match &seq.term {
                crate::ir::Term::Recur(args) if !in_nested_loop => {
                    for (j, o) in args.iter().enumerate() {
                        if j == self.slot {
                            match o {
                                Operand::Var(next) if *next == self.v || *next == self.init => {}
                                Operand::Var(next) if reaches_base(self.views, *next, self.v) => {
                                    self.saw_view_recur = true;
                                }
                                _ => {
                                    self.ok = false;
                                    return;
                                }
                            }
                        } else if let Operand::Var(x) = o
                            && (*x == self.v || *x == self.init)
                        {
                            self.ok = false;
                            return;
                        }
                    }
                }
                term => {
                    for x in crate::heap::rc::term_consumes(self.f, term) {
                        if x == self.v || x == self.init {
                            self.ok = false;
                            return;
                        }
                    }
                }
            }
        }
    }
    let mut c = Check {
        m,
        f,
        v,
        init,
        slot,
        views,
        reuse,
        ok: true,
        saw_view_recur: false,
    };
    c.walk(body, false);
    c.ok && c.saw_view_recur
}

/// Clears the borrowed positions that a call that may suspend passes a counted argument.
///
/// A borrowed argument is not consumed, so it has to outlive the call. A suspension frame was built
/// before this pass, when every call consumed its arguments, and does not save it; with the
/// position owned, the call site consumes it as before. Whether the caller owns the argument makes
/// no difference, so the signatures are not read, and no position cleared later can add one here.
fn clear_borrows_at_suspending_calls(m: &Module, signatures: &mut FxHashMap<FnId, Vec<bool>>) {
    for (_, caller) in m.functions.iter() {
        for (_, stmt) in caller.stmts.iter() {
            let Stmt::Let {
                value:
                    Value::Call {
                        callee: Callee::Direct(g),
                        args,
                        suspends: true,
                        ..
                    },
                ..
            } = stmt
            else {
                continue;
            };
            let Some(signature) = signatures.get_mut(g) else {
                continue;
            };
            let start = usize::from(m.functions[*g].env.is_some());
            for (slot, arg) in signature.iter_mut().zip(args).skip(start) {
                if matches!(arg, Operand::Var(v) if crate::heap::rc::counted(caller, *v)) {
                    *slot = false;
                }
            }
        }
    }
}

/// Clears the borrowed positions that do not remove reference counting work inside their function
/// (C2).
///
/// A borrowed parameter saves the callee one drop, but every caller then keeps its reference alive
/// across the call and drops it afterwards. A position is kept when one of these holds:
///
/// - the callee reads a counted view out of the parameter (directly, or through other views) and
///   does not consume that view: under the owned convention the view would need its own
///   `dup`/`drop` pair, and borrowing the base is what removes it;
/// - the callee reads no counted view out of the parameter at all, and some caller passes a value
///   it does not own there ([`justified_by_callers`]): under the owned convention that caller
///   would `dup` the argument for the call, and the borrow removes that `dup` and its `drop`.
///
/// A callee whose views of the parameter are all consumed (stored, returned, passed at an owned
/// position) stays owned even when a caller would have to `dup`: the owned convention is what lets
/// Perceus reuse the parameter's cell in place there, and that reuse saves more than the caller's
/// pair. Any other position moves a drop and removes nothing, so it goes back to the owned
/// convention.
///
/// Only `true` slots are cleared. Clearing a position can make a caller's view consumed at that
/// call site, or make a caller's parameter owned so that it no longer justifies its callee's
/// position, which can clear more positions, so the rule repeats until no position changes. The
/// callers' justification is recomputed every round from the tentative signatures; it only shrinks
/// as slots are cleared. The number of positions is finite and every round clears at least one, so
/// the loop terminates; the rounds are bounded by the total number of borrowed slots.
fn clear_borrows_that_save_nothing(
    m: &mut Module,
    ids: &[FnId],
    signatures: &mut FxHashMap<FnId, Vec<bool>>,
) {
    // `value_uses` reads the tentative signatures to decide which call arguments are consumed.
    write_signatures(m, ids, signatures);
    loop {
        let justified = justified_by_callers(m, ids, signatures);
        let mut to_clear: Vec<(FnId, Vec<usize>)> = Vec::new();
        for &id in ids {
            let f = &m.functions[id];
            if f.body.is_none() {
                continue;
            }
            let Some(sig) = signatures.get(&id) else {
                continue;
            };
            if !sig.contains(&true) {
                continue;
            }
            let (consumed, bases) = consumed_and_views(m, f);
            let clear: Vec<usize> = f
                .params
                .iter()
                .enumerate()
                .filter(|&(i, _)| sig.get(i) == Some(&true))
                .filter(|&(i, &p)| {
                    let views: Vec<VarId> = bases
                        .keys()
                        .copied()
                        .filter(|&view| reaches_base(&bases, view, p))
                        .collect();
                    // A view the callee reads and keeps: borrowing removes its `dup`/`drop`.
                    if views.iter().any(|view| !consumed.contains(view)) {
                        return false;
                    }
                    // A caller passes a value it does not own, and the callee stores nothing read
                    // out of the parameter (a stored view is what the owned convention lets
                    // Perceus reuse in place): borrowing removes the caller's `dup`.
                    !(views.is_empty() && justified.contains(&(id, i)))
                })
                .map(|(i, _)| i)
                .collect();
            if !clear.is_empty() {
                to_clear.push((id, clear));
            }
        }
        if to_clear.is_empty() {
            break;
        }
        for (id, clear) in to_clear {
            if let Some(sig) = signatures.get_mut(&id) {
                for i in clear {
                    sig[i] = false;
                }
            }
        }
        write_signatures(m, ids, signatures);
    }
}

/// The borrowed positions that some caller would otherwise have to `dup`: either the caller passes
/// a value it does not own (one of its counted views, or one of its own borrowed parameters), or
/// the caller passes an owned variable that it still uses after the call (or passes twice to the
/// same call). Under the owned convention that caller would `dup` the argument before the call and
/// the callee would `drop` it, so the borrow removes a `dup`/`drop` pair at that call site even
/// when the callee reads no view out of the parameter.
fn justified_by_callers(
    m: &Module,
    ids: &[FnId],
    signatures: &FxHashMap<FnId, Vec<bool>>,
) -> FxHashSet<(FnId, usize)> {
    let mut out = FxHashSet::default();
    if signatures.values().all(|sig| !sig.contains(&true)) {
        return out;
    }

    struct CallerWalk<'a> {
        m: &'a Module,
        signatures: &'a FxHashMap<FnId, Vec<bool>>,
        caller_id: FnId,
        caller: &'a Function,
        views: FxHashMap<VarId, VarId>,
        loop_summaries: FxHashMap<StmtId, LoopSummary>,
        block_after: FxHashMap<LabelId, FxHashSet<VarId>>,
        out: &'a mut FxHashSet<(FnId, usize)>,
    }

    impl CallerWalk<'_> {
        fn walk_seq(
            &mut self,
            seq_id: SeqId,
            fallthrough_after: &FxHashSet<VarId>,
            loop_after: &FxHashSet<VarId>,
        ) -> FxHashSet<VarId> {
            let seq = &self.caller.seqs[seq_id];
            let mut live = match &seq.term {
                Term::Yield(_) => fallthrough_after.clone(),
                Term::Recur(_) => loop_after.clone(),
                Term::Break { label, .. } => {
                    self.block_after.get(label).cloned().unwrap_or_default()
                }
                Term::Return(_)
                | Term::Fail(_)
                | Term::Defect(..)
                | Term::Unwind
                | Term::Unreachable => FxHashSet::default(),
            };
            for x in crate::heap::rc::term_uses(self.caller, &seq.term) {
                live.insert(x);
            }
            let empty = FxHashSet::default();
            for &sid in seq.stmts.iter().rev() {
                let stmt = &self.caller.stmts[sid];
                for d in stmt.defs() {
                    live.remove(&d);
                }
                match stmt {
                    Stmt::Let {
                        value, on_defect, ..
                    } => {
                        if let Value::Call {
                            on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                            ..
                        }
                        | Value::Fiber {
                            on_fail: Some(crate::ir::OnFail::Handle { error, body }),
                            ..
                        } = value
                        {
                            let mut h = self.walk_seq(*body, &empty, loop_after);
                            h.remove(error);
                            live.extend(h);
                        }
                        if let Some(d) = on_defect {
                            live.extend(self.walk_seq(*d, &empty, loop_after));
                        }
                        if let Value::Call {
                            callee: Callee::Direct(g),
                            args,
                            ..
                        } = value
                            && let Some(sig) = self.signatures.get(g)
                        {
                            let start = usize::from(self.m.functions[*g].env.is_some());
                            for (i, arg) in args.iter().enumerate().skip(start) {
                                let Operand::Var(v) = arg else {
                                    continue;
                                };
                                if sig.get(i) != Some(&true)
                                    || !crate::heap::rc::counted(self.caller, *v)
                                {
                                    continue;
                                }
                                let dup_in_args = args.iter().enumerate().any(|(j, other)| {
                                    j != i && matches!(other, Operand::Var(u) if u == v)
                                });
                                if self.views.contains_key(v)
                                    || !caller_owns(
                                        self.signatures,
                                        self.caller_id,
                                        self.caller,
                                        *v,
                                    )
                                    || live.contains(v)
                                    || dup_in_args
                                {
                                    self.out.insert((*g, i));
                                }
                            }
                        }
                        value.for_each_var(|v| {
                            live.insert(v);
                        });
                    }
                    Stmt::Loop {
                        vars, inits, body, ..
                    } => {
                        let inner_loop = loop_back_edge_live(
                            &self.loop_summaries,
                            &self.block_after,
                            sid,
                            vars,
                            &live,
                        );
                        let mut l = self.walk_seq(*body, &live, &inner_loop);
                        for v in vars {
                            l.remove(v);
                        }
                        for o in inits {
                            if let Operand::Var(v) = o {
                                l.insert(*v);
                            }
                        }
                        live = l;
                    }
                    Stmt::If {
                        cond, then, else_, ..
                    } => {
                        let mut a = self.walk_seq(*then, &live, loop_after);
                        a.extend(self.walk_seq(*else_, &live, loop_after));
                        if let Operand::Var(v) = cond {
                            a.insert(*v);
                        }
                        live = a;
                    }
                    Stmt::Switch {
                        on, cases, default, ..
                    } => {
                        let mut combined = FxHashSet::default();
                        for c in cases {
                            combined.extend(self.walk_seq(c.body, &live, loop_after));
                        }
                        if let Some(d) = default {
                            combined.extend(self.walk_seq(*d, &live, loop_after));
                        }
                        let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
                        combined.insert(*v);
                        live = combined;
                    }
                    Stmt::Block { label, body, .. } => {
                        self.block_after.insert(*label, live.clone());
                        live = self.walk_seq(*body, &live, loop_after);
                        self.block_after.remove(label);
                    }
                    Stmt::Protect { body, cleanup, .. } => {
                        let c = self.walk_seq(*cleanup, &live, loop_after);
                        let mut b = self.walk_seq(*body, &c, loop_after);
                        b.extend(c);
                        live = b;
                    }
                    Stmt::Dup(v) | Stmt::Drop(v) => {
                        live.insert(*v);
                    }
                }
            }
            live
        }
    }

    for &caller_id in ids {
        let caller = &m.functions[caller_id];
        let Some(root_body) = caller.body else {
            continue;
        };
        let has_candidate_call = caller.stmts.iter().any(|(_, s)| {
            matches!(
                s,
                Stmt::Let {
                    value: Value::Call {
                        callee: Callee::Direct(g),
                        ..
                    },
                    ..
                } if signatures.get(g).is_some_and(|sig| sig.contains(&true))
            )
        });
        if !has_candidate_call {
            continue;
        }
        let has_loop = caller
            .stmts
            .iter()
            .any(|(_, s)| matches!(s, Stmt::Loop { .. }));
        let loop_summaries = if has_loop {
            analyze_loops(caller, root_body)
        } else {
            FxHashMap::default()
        };
        let empty = FxHashSet::default();
        let mut walk = CallerWalk {
            m,
            signatures,
            caller_id,
            caller,
            views: view_bases(caller),
            loop_summaries,
            block_after: FxHashMap::default(),
            out: &mut out,
        };
        let _ = walk.walk_seq(root_body, &empty, &empty);
    }
    out
}

/// The counted views of `f` and, for each, the variable it reads its value out of.
fn view_bases(f: &Function) -> FxHashMap<VarId, VarId> {
    let mut bases = FxHashMap::default();
    for (_, stmt) in f.stmts.iter() {
        let Stmt::Let {
            dst: Some(d),
            value,
            ..
        } = stmt
        else {
            continue;
        };
        if crate::heap::rc::counted(f, *d)
            && let Some(base) = crate::heap::rc::view_base(f, value)
        {
            bases.insert(*d, base);
        }
    }
    bases
}

/// The counted variables a use of `f` consumes, and its counted views ([`view_bases`]).
fn consumed_and_views(m: &Module, f: &Function) -> (FxHashSet<VarId>, FxHashMap<VarId, VarId>) {
    let mut consumed = FxHashSet::default();
    for (_, stmt) in f.stmts.iter() {
        if let Stmt::Let { value, .. } = stmt {
            crate::heap::rc::value_uses(m, f, value, &mut |v, mode| {
                if mode == crate::heap::rc::Mode::Consume {
                    consumed.insert(v);
                }
            });
        }
    }
    for (_, seq) in f.seqs.iter() {
        consumed.extend(crate::heap::rc::term_consumes(f, &seq.term));
    }
    (consumed, view_bases(f))
}

fn loop_inits(f: &Function) -> FxHashSet<VarId> {
    let mut out = FxHashSet::default();
    for (_, stmt) in f.stmts.iter() {
        if let Stmt::Loop { inits, .. } = stmt {
            out.extend(inits.iter().filter_map(|init| match init {
                Operand::Var(v) => Some(*v),
                Operand::Const(_) => None,
            }));
        }
    }
    out
}

/// Whether the base chain of `view` reaches `param` through the counted views in `bases`.
///
/// A view is defined before its base is used, so a chain is no longer than the number of views;
/// the bound also stops a malformed cycle.
fn reaches_base(bases: &FxHashMap<VarId, VarId>, mut view: VarId, param: VarId) -> bool {
    for _ in 0..=bases.len() {
        if view == param {
            return true;
        }
        match bases.get(&view) {
            Some(&next) => view = next,
            None => return false,
        }
    }
    false
}

/// Writes the tentative signatures into the module, so that [`crate::heap::rc::value_uses`] reads the
/// call-site modes of the current round.
fn write_signatures(m: &mut Module, ids: &[FnId], signatures: &FxHashMap<FnId, Vec<bool>>) {
    for &id in ids {
        match signatures.get(&id) {
            Some(sig) if sig.contains(&true) => m.functions[id].borrowed = sig.clone(),
            _ => m.functions[id].borrowed.clear(),
        }
    }
}

/// Whether `v` is owned by `caller` at the call that uses it: a local, a frame-owned parameter, or
/// a parameter whose tentative signature is owned. A parameter that is still borrowed (and not
/// saved by a frame) is kept alive by the caller of `caller`, not by this frame.
fn caller_owns(
    signatures: &FxHashMap<FnId, Vec<bool>>,
    caller_id: FnId,
    caller: &Function,
    v: VarId,
) -> bool {
    if caller.env.is_some() && caller.params.first() == Some(&v) {
        return false;
    }
    let Some(i) = caller.params.iter().position(|&p| p == v) else {
        return true;
    };
    let borrowed = signatures
        .get(&caller_id)
        .and_then(|s| s.get(i))
        .copied()
        .unwrap_or(false);
    !borrowed || crate::heap::rc::saved_by_a_frame(caller, v)
}

/// The counted direct-call argument positions that a signature marks borrowed.
///
/// The environment argument of a lifted call is borrowed by the calling convention, not by a
/// signature, so it is not counted. A position whose argument is not a counted variable would
/// have no `dup` to remove and is not counted either.
fn borrowed_args(m: &Module) -> u32 {
    let mut n = 0;
    for (_, f) in m.functions.iter() {
        for (_, stmt) in f.stmts.iter() {
            let Stmt::Let {
                value:
                    Value::Call {
                        callee: Callee::Direct(g),
                        args,
                        ..
                    },
                ..
            } = stmt
            else {
                continue;
            };
            let callee = &m.functions[*g];
            if callee.external.is_some() {
                continue;
            }
            let start = usize::from(callee.env.is_some());
            for (i, o) in args.iter().enumerate().skip(start) {
                if callee.borrowed.get(i) != Some(&true) {
                    continue;
                }
                if let Operand::Var(v) = o
                    && crate::heap::rc::counted(f, *v)
                {
                    n += 1;
                }
            }
        }
    }
    n
}

/// The functions the module uses as values: a `FnRef`, or the target of a `MakeClosure` record.
///
/// Such a function may be called through [`Callee::Indirect`](crate::ir::Callee::Indirect), which
/// cannot see the signature, so it must keep the owned convention. An unreachable value left in an
/// arena only adds a conservative `false`.
pub(super) fn functions_taken_as_values(m: &Module) -> FxHashSet<FnId> {
    let mut taken = FxHashSet::default();
    for (_, f) in m.functions.iter() {
        for (_, stmt) in f.stmts.iter() {
            let Stmt::Let { value, .. } = stmt else {
                continue;
            };
            match value {
                Value::FnRef(g) => {
                    taken.insert(*g);
                }
                Value::MakeClosure { function, .. } => {
                    taken.insert(*function);
                }
                _ => {}
            }
        }
    }
    taken
}
