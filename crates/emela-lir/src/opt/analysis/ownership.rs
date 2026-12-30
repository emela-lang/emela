//! Ownership facts: which references are known to be uniquely owned (reference count one).
//!
//! # Contract
//!
//! ```text
//! Analysis ID: AnalysisId::Ownership
//! Domain / lattice: for each function, for each `let` statement, a fact per counted variable
//!                   after the statement. `Known(true)` means the variable owns the only reference
//!                   to its value; `Known(false)` means it is provably not the only owner (it is a
//!                   view, a second binding, or some use takes or duplicates the reference);
//!                   a variable without an entry is `Unknown`, the top element.
//! Transfer: forward over the control flow, derived from the reference counting pass
//!           (`heap::rc`). A destination is `Known(true)` when its value makes a new reference
//!           (`make`, `list`, `tuple`, `make_closure`) and it is not a view and no frame saves it.
//!           A view (`field`, `tuple_get`, `list_head`, `list_tail`, `env_get`, `ev_lookup`,
//!           `as_error`, `coerce` of a `ref`, the bases [`heap::rc::Bases`] records) is
//!           `Known(false)`: its value lives in its base, and the counting pass gives it a `dup`
//!           when it is live after the statement. A `dup`, a `drop`, a consuming use (a call, a
//!           container, a capture, an evidence table, a handler, `Array.set`, `defect_resume`, a
//!           yielded/broken/recurred/returned/failed value), a saved variable and the base of a
//!           second binding are `Known(false)`. A builtin or concurrency operation may store an
//!           argument, so its arguments are `Known(false)` as well; a primitive operation reads. A
//!           direct call borrows an argument at a position whose callee parameter the borrow
//!           analysis proves borrowable; the reference then stays with the caller. Everything
//!           else — a parameter, a call result, a compound statement's result — is `Unknown`
//!           unless proven otherwise. Joins intersect the `Known(true)` facts and union the
//!           `Known(false)` ones; a loop iterates to a fixpoint. A variable is uniquely owned only
//!           while no other live variable may alias it. The analysis is defined where B4 liveness
//!           is, and reads whether a view is live after its own definition (the counting pass then
//!           gives it the `dup` that shares the value) from the uses of the destination, because
//!           [`liveness::live_after`] excludes a statement's own destination by design. The
//!           `as_error` and `coerce` views share the base's own reference, not an inner one.
//! Soundness: `Known(true)` means reference count one on every path to that point, so mutating or
//!            reusing the value in place is not observable. The analysis never claims uniqueness
//!            for a value that may be shared, and it never claims it for a value it cannot follow.
//! Deopt (unknown): a consumer that gets `Unknown` does not remove the `dup`/`drop` pair the
//!                  fact would justify. It must not read `Unknown` as "uniquely owned"; the deopt
//!                  rule is "no answer means no change". `Known(false)` is also a deopt, not an
//!                  error: it says only that uniqueness is disproved.
//! Consumers: the `rc` cleanup's local-base borrow elision (`LirRules::rc_borrow`), which removes
//!            a view's `dup`/`drop` pair only when this analysis proves the root of its base
//!            chain `Known(true)`. Borrow inference (C2/PR-026) reads the borrow facts this
//!            analysis uses, not the ownership set, and Perceus reuse (C4/PR-042) does not read
//!            these facts at all: it tests uniqueness at run time.
//! ```
//!
//! # Stage
//!
//! The facts are computed where liveness is defined, [`crate::Stage::DefectsExplicit`] and later, and
//! they use [`super::borrow`]. Before that stage the answer is `Unknown`
//! (no liveness: a `protect` cleanup is not modelled). At [`crate::Stage::RefCounted`] the explicit
//! `dup`/`drop` are read as facts about the reference, so the analysis agrees with the verifier's
//! balance on those stages too.
//!
//! # Consumer
//!
//! The `rc` cleanup's local-base borrow elision reads the facts: it removes a view's `dup`/`drop`
//! pair only when the root of the view's base chain is `Known(true)` after the view's definition.
//! [`crate::opt::reuse`] (Perceus reuse, C4/PR-042) does not read the facts: it tests at run time
//! whether the value is held once, so `Unknown` here neither enables nor blocks it. The analysis
//! is computed after reference counting, so the explicit `dup` and `drop` are facts about the
//! reference it sees.
//!
//! # Status
//!
//! B6/PR-024: implemented behind the B0/PR-002 API.

use std::collections::VecDeque;
use std::collections::hash_map::Entry;
use std::rc::Rc;

use la_arena::ArenaMap;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::heap::rc::{Mode, counted, is_view, value_uses, view_base};
use crate::heap::suspend::children;
use crate::ir::{
    Callee, FnId, Function, LabelId, Module, Operand, SeqId, Stmt, StmtId, SwitchOn, Term, Value,
    VarId,
};
use crate::repr::Repr;

use super::{Analysis, AnalysisId, Fact, borrow, liveness};

/// The ownership facts of the variables after one statement. A variable without one is `Unknown`.
///
/// There may be a fact for each counted variable of the function at each of its points, so they are
/// bits: the join of two points is one operation for each 64 variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementFacts {
    /// The place of each counted variable of the function. The others never have a fact.
    places: Rc<ArenaMap<VarId, u32>>,
    /// For each 64 places, the ones that are `Known(true)` and the ones that are `Known(false)`.
    rows: Vec<[u64; 2]>,
}

impl StatementFacts {
    /// No facts, about the variables of `f`.
    fn new(f: &Function) -> Self {
        let mut places = ArenaMap::with_capacity(f.vars.len());
        let mut len = 0;
        for (v, _) in f.vars.iter() {
            if counted(f, v) {
                places.insert(v, len);
                len += 1;
            }
        }
        Self {
            places: Rc::new(places),
            rows: vec![[0; 2]; len.div_ceil(64) as usize],
        }
    }

    /// The row of `v` and its bit there.
    fn bit(&self, v: VarId) -> Option<(usize, u64)> {
        let place = *self.places.get(v)?;
        Some(((place / 64) as usize, 1 << (place % 64)))
    }

    /// The fact of `v`, or `None` if there is none.
    pub fn get(&self, v: &VarId) -> Option<Fact<bool>> {
        let (row, bit) = self.bit(*v)?;
        let [unique, shared] = self.rows[row];
        match (unique & bit != 0, shared & bit != 0) {
            (false, false) => None,
            (unique, _) => Some(Fact::Known(unique)),
        }
    }

    /// The variables that have a fact, in order, each with its fact.
    pub fn iter(&self) -> impl Iterator<Item = (VarId, Fact<bool>)> + '_ {
        let facts = self.places.iter().map(|(v, _)| (v, self.get(&v)));
        facts.filter_map(|(v, fact)| Some((v, fact?)))
    }

    /// Whether no variable has a fact.
    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(|row| *row == [0; 2])
    }

    fn insert(&mut self, v: VarId, is_unique: bool) {
        if let Some((row, bit)) = self.bit(v) {
            let [unique, shared] = &mut self.rows[row];
            *unique &= !bit;
            *shared &= !bit;
            *(if is_unique { unique } else { shared }) |= bit;
        }
    }

    fn remove(&mut self, v: VarId) {
        if let Some((row, bit)) = self.bit(v) {
            for facts in &mut self.rows[row] {
                *facts &= !bit;
            }
        }
    }

    /// Replaces these facts with others about the same function.
    fn copy_from(&mut self, other: &Self) {
        self.rows.copy_from_slice(&other.rows);
    }

    /// Joins the facts of another way to the same point, and says whether that changed these. A
    /// variable is unique only if both say so, and not unique if either says so. One without a fact
    /// is unknown, so it cannot support a `Known(true)`.
    fn join(&mut self, other: &Self) -> bool {
        let mut changed = false;
        for (row, other) in self.rows.iter_mut().zip(&other.rows) {
            let joined = [row[0] & other[0], row[1] | other[1]];
            changed |= *row != joined;
            *row = joined;
        }
        changed
    }
}

/// For each function, for each `let` statement, the ownership facts after it.
///
/// A missing function, statement or variable is `Unknown`, not "not unique"; see [`unique_after`].
pub type UniqueRefs = FxHashMap<FnId, FxHashMap<StmtId, StatementFacts>>;

/// The ownership fact of `v` after the `let` `s` of `f`.
///
/// `Fact::Unknown` means the analysis has no answer (the statement is not a keyed `let`, or the
/// variable was not followed); a consumer must deopt, not read it as "not unique".
pub fn unique_after(refs: &UniqueRefs, f: FnId, s: StmtId, v: VarId) -> Fact<bool> {
    facts_after(refs, f, s)
        .and_then(|facts| facts.get(&v))
        .unwrap_or(Fact::Unknown)
}

/// The facts after the `let` `s` of `f`, or `None` if the statement is not keyed.
pub fn facts_after(refs: &UniqueRefs, f: FnId, s: StmtId) -> Option<&StatementFacts> {
    refs.get(&f)?.get(&s)
}

/// The ownership analysis.
pub struct Ownership;

impl Analysis for Ownership {
    type Output = Fact<UniqueRefs>;

    const ID: AnalysisId = AnalysisId::Ownership;

    fn analyze(&self, m: &Module) -> Self::Output {
        // The ownership facts are defined where liveness is: before `DefectsExplicit` a `protect`
        // cleanup can be reached through an exit the liveness walk does not model, so neither
        // analysis guesses.
        if !liveness::answers(m) {
            return Fact::Unknown;
        }
        let borrows = match borrow::analyze(m) {
            Fact::Known(borrows) => borrows,
            Fact::Unknown => return Fact::Unknown,
        };
        let mut refs = UniqueRefs::default();
        for (id, f) in m.functions.iter() {
            if f.body.is_none() {
                continue;
            }
            refs.insert(id, function_facts(m, id, f, &borrows));
        }
        Fact::Known(refs)
    }
}

/// The facts of one function, or `Unknown`: what [`analyze`] has under `f`, for a consumer that asks
/// about few functions. `borrows` are the borrow facts of `m`.
pub fn of_function(
    m: &Module,
    f: FnId,
    borrows: &borrow::BorrowFacts,
) -> Fact<FxHashMap<StmtId, StatementFacts>> {
    if liveness::answers(m) {
        Fact::Known(function_facts(m, f, &m.functions[f], borrows))
    } else {
        Fact::Unknown
    }
}

/// The uniquely owned references of `m`, or `Unknown` (see the module contract).
pub fn analyze(m: &Module) -> Fact<UniqueRefs> {
    Ownership.analyze(m)
}

// The forward dataflow.
//
// The state at a point holds the facts of the counted variables the analysis follows; a variable
// without a fact is unknown.

/// A program point of one function: before the statement `at` of the sequence, or before its
/// terminator if `at` is the number of its statements.
#[derive(Debug, Clone, Copy)]
struct Point {
    seq: SeqId,
    at: usize,
}

impl Point {
    fn entry(seq: SeqId) -> Self {
        Self { seq, at: 0 }
    }
}

/// Where control goes on from the terminators in a sequence.
#[derive(Clone, Copy)]
struct Exits<'a> {
    /// From a `yield`.
    after: Option<Point>,
    /// From a `recur`: the body of the innermost loop, and the variables it gives new values.
    recur: Option<(SeqId, &'a [VarId])>,
}

/// The control flow of a function, without what its structure already says.
struct Flow<'a> {
    f: &'a Function,
    exits: ArenaMap<SeqId, Exits<'a>>,
    /// Where a `break` to a label goes on.
    breaks: FxHashMap<LabelId, Point>,
}

impl<'a> Flow<'a> {
    fn new(f: &'a Function, body: SeqId) -> Self {
        let mut flow = Self {
            f,
            exits: ArenaMap::with_capacity(f.seqs.len()),
            breaks: FxHashMap::default(),
        };
        let exits = Exits {
            after: None,
            recur: None,
        };
        flow.enter(body, exits);
        flow
    }

    /// Notes the exits of `id` and of the sequences in it.
    fn enter(&mut self, id: SeqId, exits: Exits<'a>) {
        self.exits.insert(id, exits);
        let f = self.f;
        for (at, &sid) in f.seqs[id].stmts.iter().enumerate() {
            let next = Point {
                seq: id,
                at: at + 1,
            };
            let mut inner = Exits {
                after: Some(next),
                ..exits
            };
            match &f.stmts[sid] {
                // A landing leaves the sequence.
                Stmt::Let { .. } => inner.after = None,
                Stmt::Loop { vars, body, .. } => inner.recur = Some((*body, vars)),
                Stmt::Block { label, .. } => {
                    self.breaks.insert(*label, next);
                }
                Stmt::Protect { body, cleanup, .. } => {
                    // Not present from `DefectsExplicit` on; followed for completeness.
                    inner.after = Some(Point::entry(*cleanup));
                    self.enter(*body, inner);
                    self.enter(*cleanup, exits);
                    continue;
                }
                Stmt::If { .. } | Stmt::Switch { .. } | Stmt::Dup(_) | Stmt::Drop(_) => {}
            }
            for c in children(&f.stmts[sid]) {
                self.enter(c, inner);
            }
        }
    }

    /// Where control goes on from the terminator of `id`.
    fn after(&self, id: SeqId) -> Option<Point> {
        match &self.f.seqs[id].term {
            Term::Yield(_) => self.exits[id].after,
            Term::Break { label, .. } => self.breaks.get(label).copied(),
            Term::Recur(_) => self.exits[id].recur.map(|(body, _)| Point::entry(body)),
            Term::Return(_)
            | Term::Fail(_)
            | Term::Defect(..)
            | Term::Unwind
            | Term::Unreachable => None,
        }
    }
}

/// The states met so far, by point, and the points whose state changed since the walk was there.
struct States {
    /// The place in `at` of the entry of each sequence; its other points follow.
    first: ArenaMap<SeqId, usize>,
    at: Vec<Option<StatementFacts>>,
    work: VecDeque<Point>,
}

impl States {
    fn new(f: &Function) -> Self {
        let mut first = ArenaMap::with_capacity(f.seqs.len());
        let mut points = 0;
        for (id, seq) in f.seqs.iter() {
            first.insert(id, points);
            points += seq.stmts.len() + 1;
        }
        Self {
            first,
            at: vec![None; points],
            work: VecDeque::new(),
        }
    }

    fn get(&self, p: Point) -> Option<&StatementFacts> {
        self.at[self.first[p.seq] + p.at].as_ref()
    }

    /// Control may come to `p` with `state`.
    fn reach(&mut self, p: Point, state: &StatementFacts) {
        let changed = match &mut self.at[self.first[p.seq] + p.at] {
            Some(old) => old.join(state),
            none => {
                *none = Some(state.clone());
                true
            }
        };
        if changed {
            self.work.push_back(p);
        }
    }
}

/// The per-function facts, from the function's entry to a fixpoint over the control-flow graph.
fn function_facts(
    m: &Module,
    f_id: FnId,
    f: &Function,
    borrows: &borrow::BorrowFacts,
) -> FxHashMap<StmtId, StatementFacts> {
    let Some(body) = f.body else {
        return FxHashMap::default();
    };
    let used = uses_of(f);
    let flow = Flow::new(f, body);

    let mut state = StatementFacts::new(f);
    for (index, &p) in f.params.iter().enumerate() {
        if !counted(f, p) {
            continue;
        }
        // The environment parameter of a lifted function is borrowed by the caller, unless a frame
        // may keep it (`owned_borrowed`); reference counting then dups it at the start, so it is
        // not the only owner either way. Any other parameter is kept by the caller when the borrow
        // analysis proves the callee may borrow it; an owned parameter may or may not have been
        // duplicated at the call site, so its uniqueness is not known.
        let env = index == 0 && f.env.is_some();
        let borrowed = borrows.borrowed(f_id, index) == Fact::Known(true);
        if env || borrowed {
            not_unique(&mut state, p);
        }
    }

    let mut states = States::new(f);
    states.reach(Point::entry(body), &state);
    let mut facts: FxHashMap<StmtId, StatementFacts> = FxHashMap::default();
    // The walk starts at a point again only after its state changed. Under `join` the fact of a
    // variable changes at most twice (known, then absent, then not unique). The points are counted
    // in the graph: a `Switch` has a terminator per arm, so there may be many more points than
    // statements.
    let bound = states.at.len() * (2 * f.vars.len() + 1) + 1;
    let mut steps = 0;
    while let Some(start) = states.work.pop_front() {
        steps += 1;
        debug_assert!(steps <= bound, "the ownership analysis does not converge");
        let known = states.get(start).expect("a point is reached with a state");
        state.copy_from(known);
        let stmts = &f.seqs[start.seq].stmts;
        let mut at = start.at;
        loop {
            let Some(&sid) = stmts.get(at) else {
                term_transfer(f, &flow, start.seq, &mut state);
                if let Some(next) = flow.after(start.seq) {
                    states.reach(next, &state);
                }
                break;
            };
            let stmt = &f.stmts[sid];
            transfer(m, f, borrows, &used, sid, &mut state);
            if let Stmt::Let { .. } = stmt {
                match facts.entry(sid) {
                    Entry::Occupied(mut record) => {
                        record.get_mut().join(&state);
                    }
                    Entry::Vacant(record) => {
                        record.insert(state.clone());
                    }
                }
            }
            match stmt {
                // The cleanup runs after the body.
                Stmt::Protect { body, .. } => states.reach(Point::entry(*body), &state),
                _ => {
                    for c in children(stmt) {
                        states.reach(Point::entry(c), &state);
                    }
                }
            }
            match stmt {
                // The only way to the next statement is this one, so the walk goes on there.
                Stmt::Let { .. } | Stmt::Dup(_) | Stmt::Drop(_) => at += 1,
                // The sequences in the statement go on after it.
                Stmt::If { .. }
                | Stmt::Switch { .. }
                | Stmt::Loop { .. }
                | Stmt::Block { .. }
                | Stmt::Protect { .. } => break,
            }
        }
    }
    facts
}

fn not_unique(state: &mut StatementFacts, v: VarId) {
    state.insert(v, false);
}

/// Turns the state before `sid` into the one after it.
fn transfer(
    m: &Module,
    f: &Function,
    borrows: &borrow::BorrowFacts,
    used: &FxHashSet<VarId>,
    sid: StmtId,
    state: &mut StatementFacts,
) {
    match &f.stmts[sid] {
        Stmt::Let {
            dst,
            value,
            on_suspend,
            ..
        } => {
            apply_uses(m, f, borrows, value, state);

            // A constructor that writes into a cell consumes the variable of the cell.
            if let Some(&old) = f.reuse.get(&sid)
                && counted(f, old)
            {
                not_unique(state, old);
            }

            if let Some(d) = *dst
                && counted(f, d)
            {
                let saved = on_suspend.as_ref().is_some_and(|s| s.saved.contains(&d));
                if saved {
                    state.insert(d, false);
                } else if is_fresh(value) && !is_view(f, value) {
                    state.insert(d, true);
                } else if is_view(f, value) || matches!(value, Value::Const(_)) {
                    state.insert(d, false);
                } else {
                    // A parameter, a call or builtin result, a compound value: not proven.
                    state.remove(d);
                }
            }

            // A view that is used after its definition gets a `dup` from the counting pass, so the
            // value it reads has a second reference. A view of an inner reference (`field`,
            // `list_head`, …) shares that inner value with its base; a view of the same reference
            // (`coerce`, `as_error`) shares the base's own reference, so the base is not unique.
            // A view that is never used again is dropped without a `dup` and shares nothing. B4
            // decides the live variables; this reads the use of the destination from the same
            // walk, because the liveness sets exclude a statement's own destination.
            if is_view(f, value)
                && let Some(base) = view_base(f, value)
                && counted(f, base)
                && same_value_view(f, value)
                && dst.is_some_and(|d| used.contains(&d))
            {
                not_unique(state, base);
            }

            // A suspension edge moves the saved variables into a heap frame.
            if let Some(suspend) = on_suspend {
                for &v in &suspend.saved {
                    if counted(f, v) {
                        not_unique(state, v);
                    }
                }
            }
        }
        Stmt::If { dst, .. } | Stmt::Switch { dst, .. } | Stmt::Block { dst, .. } => {
            if let Some(d) = dst {
                state.remove(*d);
            }
        }
        Stmt::Loop {
            dst, vars, inits, ..
        } => {
            if let Some(d) = dst {
                state.remove(*d);
            }
            // The initial values move into the loop variables, which are rebound at the head and
            // by every `recur`.
            for o in inits {
                if let Operand::Var(v) = o
                    && counted(f, *v)
                {
                    not_unique(state, *v);
                }
            }
            for &v in vars {
                state.remove(v);
            }
        }
        Stmt::Protect { dst, .. } => {
            if let Some(d) = dst {
                state.remove(*d);
            }
        }
        // A second reference exists after a `dup`, and the value leaves on a `drop`.
        Stmt::Dup(v) | Stmt::Drop(v) => not_unique(state, *v),
    }
}

/// Turns the state before the terminator of `id` into the one after it.
fn term_transfer(f: &Function, flow: &Flow<'_>, id: SeqId, state: &mut StatementFacts) {
    match &f.seqs[id].term {
        Term::Yield(Some(v)) | Term::Break { value: Some(v), .. } => {
            if let Operand::Var(v) = v
                && counted(f, *v)
            {
                not_unique(state, *v);
            }
        }
        Term::Recur(args) => {
            for &v in flow.exits[id].recur.map_or(&[][..], |(_, vars)| vars) {
                state.remove(v);
            }
            for o in args {
                if let Operand::Var(v) = o
                    && counted(f, *v)
                {
                    not_unique(state, *v);
                }
            }
        }
        Term::Return(Some(v)) => {
            if let Operand::Var(v) = v
                && counted(f, *v)
            {
                not_unique(state, *v);
            }
        }
        Term::Fail(v) | Term::Defect(v, _) => {
            if let Operand::Var(v) = v
                && counted(f, *v)
            {
                not_unique(state, *v);
            }
        }
        Term::Yield(None)
        | Term::Return(None)
        | Term::Break { value: None, .. }
        | Term::Unwind
        | Term::Unreachable => {}
    }
}

/// Applies the reference counting use modes of `value` to the state. A call is charged by its
/// borrowing convention: a direct callee's borrowable parameter keeps the argument owned by the
/// caller, every other argument may be kept or duplicated.
fn apply_uses(
    m: &Module,
    f: &Function,
    borrows: &borrow::BorrowFacts,
    value: &Value,
    state: &mut StatementFacts,
) {
    match value {
        Value::Call { callee, args, .. } => match callee {
            Callee::Direct(g) => {
                let external = m.functions[*g].external.is_some();
                for (i, o) in args.iter().enumerate() {
                    let Operand::Var(v) = o else { continue };
                    if !counted(f, *v) {
                        continue;
                    }
                    let borrowed = !external && borrows.borrowed(*g, i) == Fact::Known(true);
                    if !borrowed {
                        not_unique(state, *v);
                    }
                }
            }
            // The callee value of an indirect or operation call is borrowed; the arguments are
            // not.
            Callee::Indirect(_) | Callee::Op { .. } => {
                for o in args {
                    if let Operand::Var(v) = o
                        && counted(f, *v)
                    {
                        not_unique(state, *v);
                    }
                }
            }
        },
        // The runtime dups what it keeps, but a builtin or concurrency operation may store an
        // argument in an object this analysis does not follow. Only a primitive operation is a
        // pure read.
        Value::Builtin { args, .. } | Value::Fiber { args, .. } => {
            for o in args {
                if let Operand::Var(v) = o
                    && counted(f, *v)
                {
                    not_unique(state, *v);
                }
            }
        }
        _ => value_uses(m, f, value, &mut |v, mode| {
            if mode == Mode::Consume {
                not_unique(state, v);
            }
        }),
    }
}

/// A value that makes a new reference when it is bound to its destination.
fn is_fresh(value: &Value) -> bool {
    matches!(
        value,
        Value::Make { .. } | Value::Tuple(_) | Value::List { .. } | Value::MakeClosure { .. }
    )
}

/// A view that reads the same reference as its base (`coerce` of a `ref`, `as_error`), rather than
/// an inner value held by the base.
fn same_value_view(f: &Function, value: &Value) -> bool {
    match value {
        Value::Coerce(x) => f.vars[*x].repr == Repr::Ref,
        Value::AsError { .. } => true,
        _ => false,
    }
}

/// Every variable some statement or terminator reads, including the unreachable ones. A variable
/// is used only after its definition, so this is the liveness fact the view rule needs for a
/// statement's own destination, which [`liveness::live_after`] excludes by design.
fn uses_of(f: &Function) -> FxHashSet<VarId> {
    let mut used = FxHashSet::default();
    for (_, stmt) in f.stmts.iter() {
        match stmt {
            Stmt::Let {
                value, on_suspend, ..
            } => {
                value.for_each_var(|v| {
                    used.insert(v);
                });
                if let Some(suspend) = on_suspend {
                    used.extend(suspend.saved.iter().copied());
                }
            }
            Stmt::If { cond, .. } => {
                if let Operand::Var(v) = cond {
                    used.insert(*v);
                }
            }
            Stmt::Switch { on, .. } => {
                let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
                used.insert(*v);
            }
            Stmt::Loop { inits, .. } => {
                for o in inits {
                    if let Operand::Var(v) = o {
                        used.insert(*v);
                    }
                }
            }
            Stmt::Block { .. } | Stmt::Protect { .. } => {}
            Stmt::Dup(v) | Stmt::Drop(v) => {
                used.insert(*v);
            }
        }
    }
    for (_, seq) in f.seqs.iter() {
        let operands = |os: &[Operand], used: &mut FxHashSet<VarId>| {
            for o in os {
                if let Operand::Var(v) = o {
                    used.insert(*v);
                }
            }
        };
        match &seq.term {
            Term::Yield(v) | Term::Return(v) | Term::Break { value: v, .. } => {
                operands(v.as_slice(), &mut used);
            }
            Term::Fail(v) | Term::Defect(v, _) => {
                if let Operand::Var(v) = v {
                    used.insert(*v);
                }
            }
            Term::Recur(args) => operands(args, &mut used),
            Term::Unwind | Term::Unreachable => {}
        }
    }
    used
}
