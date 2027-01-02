//! Field-level ownership: a product is taken apart before one of its fields is consumed, so that
//! nothing but the variable holds the field.
//!
//! `S(cells: Array.set(s.cells, i, v), ..s)` reads the other fields of `s` after the call. A
//! variable is live as a whole, so `s` keeps its reference to `cells` during the call, and
//! `Array.set` copies the array. A field may be read earlier, because values do not change. With
//! every read before the call, `s` is dead there, and reference counting and [`super::reuse`] move
//! the array out of it.
//!
//! # Contract
//!
//! ```text
//! Rule ID: field reads
//! Theory: code motion of a pure read, for the liveness that Perceus reference counting starts from.
//! Equation: S; y = b.j   ⇒   y = b.j; S         (S consumes a view of b)
//!           x = b.i; S; y = b.i   ⇒   x = b.i; S[y := x]
//! Preconditions: the module is at Stage::ClosuresConverted. `b` is a tuple, or a value of an enum
//!         with one variant that is neither an error nor external, so that each read is valid
//!         wherever `b` is in scope.
//! Postconditions: the module verifies. In a sequence that the pass changed, `b` is dead at the
//!         first consuming statement after the last non-read use of `b` from which control reaches
//!         a later read in that sequence.
//! Preserves: evaluation order, effects, failures, and the points at which a finalizer runs. `b` and
//!         the fields that nothing reads are released earlier.
//! Deopt: a type that may hold a finalizer; a type that a backend may hold by value; a view of the
//!         environment, whose closure keeps it alive. Reads stay behind the last use of `b` that is
//!         not a read. Arms that leave early before a later read in the enclosing sequence keep
//!         their reads. A loop that `b` comes into from outside is not entered: the next turn needs
//!         `b` again.
//! Budget: a scan of the live range of each product that is read twice or more.
//! Measures: Stats::field_reads (the reads moved or replaced by an earlier one).
//! ```
//!
//! # Where the reads go
//!
//! They go in front of the first statement that consumes a view of `b` on a path to a later read,
//! in the innermost sequence that holds both. The arms of a `match` where nothing is consumed before
//! a read keep their reads, and so does an arm that leaves before the other reads.
//!
//! Borrow inference has not run yet, so an argument of a call counts as consumed, and some reads move
//! for nothing. A function that then takes all its counted views of a parameter over owns the
//! parameter, and a caller that keeps the value makes one `dup` for the call.
//!
//! Where the statement that consumes the field may suspend, the frame saves the other fields that
//! are read later, instead of `b`: at most one slot for each, while the cell of `b` is free.

use std::ops::Range;

use rustc_hash::FxHashMap;

use emela_core::Type;
use emela_core::opt::reduce::may_hold_finalizer;

use super::multi_return::optional_parts;
use super::reuse::by_value;
use super::sra::{rewrite_stmt, rewrite_term};
use crate::heap::compact;
use crate::heap::rc::{Mode, counted, term_consumes, value_uses, view_base};
use crate::heap::suspend::children;
use crate::ir::{
    FnId, Function, LabelId, Module, OnFail, Operand, SeqId, Stmt, StmtId, SwitchOn, Term, Value,
    VarId,
};

/// Moves the reads of every function. Returns the number of reads moved or replaced.
pub(crate) fn run(m: &mut Module) -> u32 {
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut moved = 0;
    for id in ids {
        let f = &m.functions[id];
        let Some(body) = f.body else { continue };
        let uses = count_uses(f);
        if !uses.values().any(|u| u.reads > 1) {
            continue;
        }
        let mut h = Hoist {
            m,
            f: f.clone(),
            uses,
            views: views(f),
            optional: optional_parts(m, f),
            renames: FxHashMap::default(),
            moved: 0,
        };
        for p in h.f.params.clone() {
            h.base(p, body, 0);
        }
        h.walk(body);
        if h.moved > 0 {
            moved += h.moved;
            let f = h.finish();
            m.functions[id] = f;
            super::check_function(m, id);
        }
    }
    moved
}

/// How often a variable is used, and how many of the uses read a field.
#[derive(Default, Clone, Copy, PartialEq)]
struct Uses {
    reads: u32,
    others: u32,
}

/// The variable and slot that a statement reads, and where it puts the value.
fn read(stmt: &Stmt) -> Option<(VarId, usize, Option<VarId>)> {
    match stmt {
        Stmt::Let {
            dst,
            value: Value::Field { base, index, .. } | Value::TupleGet { base, index },
            ..
        } => Some((*base, *index, *dst)),
        _ => None,
    }
}

/// Applies `use_` to the variables the statement itself uses, not those of the sequences in it.
pub(super) fn stmt_uses(stmt: &Stmt, mut use_: impl FnMut(VarId)) {
    match stmt {
        Stmt::Let { value, .. } => value.for_each_var(use_),
        Stmt::If { cond, .. } => operand_uses([cond], use_),
        Stmt::Switch { on, .. } => {
            let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
            use_(*v);
        }
        Stmt::Loop { inits, .. } => operand_uses(inits, use_),
        Stmt::Block { .. } | Stmt::Protect { .. } => {}
        Stmt::Dup(v) | Stmt::Drop(v) => use_(*v),
    }
}

pub(super) fn term_uses(term: &Term, use_: impl FnMut(VarId)) {
    operand_uses(term.operands(), use_);
}

fn operand_uses<'a>(os: impl IntoIterator<Item = &'a Operand>, mut use_: impl FnMut(VarId)) {
    for o in os {
        if let Operand::Var(v) = o {
            use_(*v);
        }
    }
}

fn count_uses(f: &Function) -> FxHashMap<VarId, Uses> {
    let mut uses: FxHashMap<VarId, Uses> = FxHashMap::default();
    for (_, seq) in f.seqs.iter() {
        for &s in &seq.stmts {
            let stmt = &f.stmts[s];
            if let Some((base, ..)) = read(stmt) {
                uses.entry(base).or_default().reads += 1;
            } else {
                stmt_uses(stmt, |v| uses.entry(v).or_default().others += 1);
            }
        }
        term_uses(&seq.term, |v| uses.entry(v).or_default().others += 1);
    }
    uses
}

/// The base of each view.
fn views(f: &Function) -> FxHashMap<VarId, VarId> {
    f.stmts
        .iter()
        .filter_map(|(_, s)| match s {
            Stmt::Let {
                dst: Some(d),
                value,
                ..
            } if counted(f, *d) => Some((*d, view_base(f, value)?)),
            _ => None,
        })
        .collect()
}

struct Hoist<'a> {
    m: &'a Module,
    f: Function,
    uses: FxHashMap<VarId, Uses>,
    views: FxHashMap<VarId, VarId>,
    /// The results of the calls that give an optional value: the ones that are valid only where
    /// the first, the key, is true ([`super::multi_return`]).
    optional: FxHashMap<VarId, Vec<VarId>>,
    /// The destination of a removed read → the variable that already holds the slot. The function
    /// is rewritten at the end, so until then each variable met is looked up here.
    renames: FxHashMap<VarId, VarId>,
    moved: u32,
}

impl Hoist<'_> {
    fn finish(self) -> Function {
        let mut f = self.f;
        for (_, stmt) in f.stmts.iter_mut() {
            rewrite_stmt(stmt, &self.renames);
        }
        for (_, seq) in f.seqs.iter_mut() {
            rewrite_term(&mut seq.term, &self.renames);
        }
        compact(&f)
    }

    fn name(&self, v: VarId) -> VarId {
        self.renames.get(&v).copied().unwrap_or(v)
    }

    /// Looks at every variable defined in the sequence, outer products before the ones read out of
    /// them: sharing two reads of a slot is what gives the inner product all of its reads.
    fn walk(&mut self, id: SeqId) {
        let mut i = 0;
        while let Some(&s) = self.f.seqs[id].stmts.get(i) {
            i += 1;
            let mut defs: Vec<VarId> = self.f.stmts[s].defs().collect();
            if defs.first().is_some_and(|d| self.optional.contains_key(d)) {
                defs.truncate(1);
            }
            for d in defs {
                self.base(d, id, i);
            }
            if let Stmt::If {
                cond: Operand::Var(c),
                then,
                ..
            } = self.f.stmts[s]
            {
                for d in self.optional.get(&c).cloned().unwrap_or_default() {
                    let (all, here) = (self.uses.get(&d).copied(), self.uses_in_seq(d, then));
                    if all.is_some_and(|all| all == here) {
                        self.base(d, then, 0);
                    }
                }
            }
            if let Stmt::Loop { vars, body, .. } = &self.f.stmts[s] {
                let body = *body;
                for v in vars.clone() {
                    self.base(v, body, 0);
                }
            }
            for c in children(&self.f.stmts[s]) {
                self.walk(c);
            }
        }
    }

    /// Moves the reads of `b`, whose scope starts at `from` in the sequence.
    fn base(&mut self, b: VarId, id: SeqId, from: usize) {
        if self.uses.get(&b).is_some_and(|u| u.reads > 1) && self.eligible(b) {
            self.seq(b, id, from, &[]);
        }
    }

    fn eligible(&self, b: VarId) -> bool {
        let core = &self.m.core;
        let ty = self.f.vars[b].ty;
        let product = match core.ty(ty) {
            Type::Tuple(_) => true,
            Type::Enum(id, _) => {
                let def = &core.enums[*id];
                def.variants.len() == 1 && !def.error && !def.external
            }
            _ => false,
        };
        product
            && !by_value(core, ty, &[], 0)
            && !may_hold_finalizer(core, ty)
            && !(self.f.env.is_some()
                && self
                    .f
                    .params
                    .first()
                    .is_some_and(|&env| self.is_view(b, env)))
    }

    /// Whether `v` is read out of `b`, directly or through other views.
    fn is_view(&self, v: VarId, b: VarId) -> bool {
        let mut v = self.name(v);
        while let Some(&base) = self.views.get(&v) {
            v = self.name(base);
            if v == b {
                return true;
            }
        }
        false
    }

    /// Moves the reads of `b` from `from` on in the sequence, after which nothing uses `b`. `have`
    /// are the slots that variables in scope hold.
    fn seq(&mut self, b: VarId, id: SeqId, from: usize, have: &[(usize, VarId)]) {
        let mut in_term = false;
        term_uses(&self.f.seqs[id].term, |v| in_term |= self.name(v) == b);
        if in_term {
            return;
        }
        // The reads may go up to `start`, and `last` is the last statement with a use of `b`.
        let (mut start, mut last) = (from, None);
        let mut left = self.uses[&b].reads + self.uses[&b].others;
        for i in from..self.f.seqs[id].stmts.len() {
            if left == 0 {
                break;
            }
            let uses = self.uses_in(b, self.f.seqs[id].stmts[i]);
            left -= uses.reads + uses.others;
            if uses.others > 0 {
                start = i + 1;
            }
            if uses.others + uses.reads > 0 {
                last = Some(i);
            }
        }
        let Some(last) = last else { return };
        let mut have = have.to_vec();
        let mut breaks = FxHashMap::default();
        for i in from..last {
            let s = self.f.seqs[id].stmts[i];
            if i >= start {
                match self.stmt_consumes(b, s, false, &mut breaks) {
                    Some(false) => {}
                    Some(true) => return self.hoist(b, id, i..last + 1, have),
                    None => return,
                }
            }
            if let Some((base, slot, Some(d))) = read(&self.f.stmts[s])
                && self.name(base) == b
            {
                have.push((slot, d));
            }
        }
        for c in self.arms(b, self.f.seqs[id].stmts[last]) {
            self.seq(b, c, 0, &have);
        }
    }

    /// The sequences in the statement after which nothing uses `b`, if nothing does after the
    /// statement.
    fn arms(&self, b: VarId, s: StmtId) -> Vec<SeqId> {
        match &self.f.stmts[s] {
            Stmt::Loop { .. } => Vec::new(),
            Stmt::Protect { body, cleanup, .. } => {
                let uses = self.uses_in_seq(b, *cleanup);
                if uses.reads + uses.others == 0 {
                    vec![*body]
                } else {
                    vec![*cleanup]
                }
            }
            stmt => children(stmt),
        }
    }

    fn uses_in(&self, b: VarId, s: StmtId) -> Uses {
        let stmt = &self.f.stmts[s];
        let mut uses = Uses::default();
        if let Some((base, ..)) = read(stmt) {
            uses.reads += u32::from(self.name(base) == b);
            return uses;
        }
        stmt_uses(stmt, |v| uses.others += u32::from(self.name(v) == b));
        for c in children(stmt) {
            let inner = self.uses_in_seq(b, c);
            uses.reads += inner.reads;
            uses.others += inner.others;
        }
        uses
    }

    fn uses_in_seq(&self, b: VarId, id: SeqId) -> Uses {
        let seq = &self.f.seqs[id];
        let mut uses = Uses::default();
        for &s in &seq.stmts {
            let inner = self.uses_in(b, s);
            uses.reads += inner.reads;
            uses.others += inner.others;
        }
        term_uses(&seq.term, |v| uses.others += u32::from(self.name(v) == b));
        uses
    }

    /// Whether a view of `b` is known to be consumed where control goes on after the statement,
    /// given whether one was before it. `None` if control does not go on. `breaks` tracks exits to
    /// each label; a consumption only reached via `Recur` in a loop is conservatively ignored.
    fn stmt_consumes(
        &self,
        b: VarId,
        s: StmtId,
        before: bool,
        breaks: &mut FxHashMap<LabelId, bool>,
    ) -> Option<bool> {
        match &self.f.stmts[s] {
            Stmt::Let { value, .. } => {
                let mut consumed = before;
                value_uses(self.m, &self.f, value, &mut |v, mode| {
                    consumed |= mode == Mode::Consume && self.is_view(v, b);
                });
                if let Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } = value
                    && let Some(OnFail::Break(label)) = on_fail
                {
                    *breaks.entry(*label).or_default() |= consumed;
                }
                Some(consumed)
            }
            stmt @ (Stmt::If { .. } | Stmt::Switch { .. }) => children(stmt)
                .into_iter()
                .filter_map(|c| self.seq_consumes(b, c, before, breaks))
                .reduce(|x, y| x | y),
            Stmt::Loop { inits, body, .. } => {
                let mut consumed = before;
                operand_uses(inits, |v| consumed |= self.is_view(v, b));
                self.seq_consumes(b, *body, consumed, breaks)
            }
            Stmt::Block { label, body, .. } => {
                let end = self.seq_consumes(b, *body, before, breaks);
                match (end, breaks.remove(label)) {
                    (Some(x), Some(y)) => Some(x | y),
                    (x, y) => x.or(y),
                }
            }
            Stmt::Protect { body, cleanup, .. } => {
                let end = self.seq_consumes(b, *body, before, breaks)?;
                self.seq_consumes(b, *cleanup, end, breaks)
            }
            Stmt::Dup(_) | Stmt::Drop(_) => Some(before),
        }
    }

    fn seq_consumes(
        &self,
        b: VarId,
        id: SeqId,
        before: bool,
        breaks: &mut FxHashMap<LabelId, bool>,
    ) -> Option<bool> {
        let seq = &self.f.seqs[id];
        let mut consumed = before;
        for &s in &seq.stmts {
            consumed = self.stmt_consumes(b, s, consumed, breaks)?;
        }
        consumed |= term_consumes(&self.f, &seq.term)
            .into_iter()
            .any(|v| self.is_view(v, b));
        match &seq.term {
            Term::Yield(_) => Some(consumed),
            Term::Break { label, .. } => {
                *breaks.entry(*label).or_default() |= consumed;
                None
            }
            _ => None,
        }
    }

    /// Moves the reads of `b` in the statements `range` of the sequence in front of them.
    fn hoist(&mut self, b: VarId, id: SeqId, range: Range<usize>, mut have: Vec<(usize, VarId)>) {
        let at = range.start;
        let mut taken = Vec::new();
        self.take(b, id, range, &mut taken);
        self.moved += taken.len() as u32;
        let mut hoisted = Vec::new();
        for s in taken {
            // A read without a destination reads nothing.
            let Some((_, slot, Some(d))) = read(&self.f.stmts[s]) else {
                continue;
            };
            let ty = self.f.vars[d].ty;
            match have
                .iter()
                .find(|&&(k, v)| k == slot && self.f.vars[v].ty == ty)
            {
                Some(&(_, v)) => {
                    self.renames.insert(d, v);
                    let more = self.uses.get(&d).copied().unwrap_or_default();
                    let uses = self.uses.entry(v).or_default();
                    uses.reads += more.reads;
                    uses.others += more.others;
                }
                None => {
                    have.push((slot, d));
                    hoisted.push(s);
                }
            }
        }
        self.f.seqs[id].stmts.splice(at..at, hoisted);
    }

    /// Takes the reads of `b` out of the statements `range` of the sequence, and out of the sequences
    /// in them.
    fn take(&mut self, b: VarId, id: SeqId, range: Range<usize>, taken: &mut Vec<StmtId>) {
        let at = range.start;
        let stmts: Vec<StmtId> = self.f.seqs[id].stmts.drain(range).collect();
        let mut kept = Vec::new();
        for s in stmts {
            if read(&self.f.stmts[s]).is_some_and(|(base, ..)| self.name(base) == b) {
                taken.push(s);
                continue;
            }
            for c in children(&self.f.stmts[s]) {
                self.take(b, c, 0..self.f.seqs[c].stmts.len(), taken);
            }
            kept.push(s);
        }
        self.f.seqs[id].stmts.splice(at..at, kept);
    }
}
