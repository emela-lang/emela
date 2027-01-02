//! Deferral of the reference of a view: the first half of Perceus reuse ([`super::reuse`] is the
//! second).
//!
//! Reference counting ([`crate::heap::rc`]) gives a view (`field`, `list_tail`, …) a reference right
//! after the statement that defines it, so that its base may be released before the view's last
//! use. Between that `dup` and the release of the base, the base itself keeps the value alive, and
//! the reference buys nothing. This pass moves each such `dup` down to the point where it is first
//! needed, on every path separately.
//!
//! # Contract
//!
//! ```text
//! Rule ID: reuse/defer
//! Theory: Perceus reference counting; `dup` is pushed down into the branches.
//! Equation: dup x; S; drop v  ⇒  S; dup x; drop v       (v keeps x alive during S)
//!           dup x; S; drop x  ⇒  S                      (v keeps x alive during S)
//!           dup x; if c { A } else { B }  ⇒  if c { dup x; A } else { dup x; B }
//! Preconditions: the module is at Stage::RefCounted and balanced. `x` is a view, and a variable
//!         of its base chain owns a reference or is a borrowed parameter.
//! Postconditions: balanced. A view that is read without a reference of its own is in
//!         Function::rc_local_bases, which the balance check reads.
//! Preserves: evaluation order, effects, landings, and the position of every `drop` that is left.
//!         A `drop` that is removed with its `dup` is never the one that frees the value, because
//!         the base still holds it.
//! Deopt: a function that suspends (a frame owns what it saves) is left alone. A `dup` is not
//!         moved into a loop that takes or releases the view or a base of it.
//! Budget: one walk of the statements of a function.
//! Measures: Stats::rc_deferred (the pairs that disappeared).
//! ```

use rustc_hash::{FxHashMap, FxHashSet};

use crate::heap::rc::{
    Bases, Mode, borrowed_param, counted, is_view, landings, operand_vars, term_consumes,
    value_uses,
};
use crate::heap::suspend::children;
use crate::ir::{FnId, Function, LabelId, Module, SeqId, Stmt, StmtId, Term, VarId};

/// Moves the references of the views of every function down. Returns the number of `dup`/`drop`
/// pairs that disappeared.
pub(crate) fn run(m: &mut Module) -> u32 {
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    let mut removed = 0;
    for id in ids {
        let f = &m.functions[id];
        let Some(body) = f.body else { continue };
        if f.suspends || !f.stmts.iter().any(|(_, s)| matches!(s, Stmt::Dup(_))) {
            continue;
        }
        let mut state = State::default();
        for &p in &f.params {
            if counted(f, p) && !borrowed_param(f, p) {
                state.tokens.insert(p, 1);
            }
        }
        let mut d = Defer {
            m,
            bases: Bases::new(f),
            f: f.clone(),
            labels: FxHashMap::default(),
            joins: Vec::new(),
            removed: 0,
            moved: false,
            balanced: true,
        };
        d.seq(body, state, None);
        if d.moved && d.balanced {
            removed += d.removed;
            let f = d.f;
            m.functions[id] = f;
            super::check_function(m, id);
        }
    }
    removed
}

/// What the variables own at a point.
#[derive(Clone, Default)]
struct State {
    /// The references each variable owns; no entry for none.
    tokens: FxHashMap<VarId, u32>,
    /// The views whose first `dup` has not been emitted yet, in the order of those `dup`s.
    pending: Vec<VarId>,
}

/// An edge into the end of a compound statement: the sequence it leaves, whose terminator takes it
/// there, and the state it brings.
struct Edge {
    from: SeqId,
    state: State,
}

struct Defer<'a> {
    m: &'a Module,
    f: Function,
    bases: Bases,
    labels: FxHashMap<LabelId, usize>,
    joins: Vec<Vec<Edge>>,
    removed: u32,
    /// Whether a `dup` was taken from its place. A function where none was is as it was.
    moved: bool,
    /// Whether every reference taken was there. A function where one was not is left as it was.
    balanced: bool,
}

impl Defer<'_> {
    fn seq(&mut self, id: SeqId, mut st: State, yield_to: Option<usize>) {
        let stmts = self.f.seqs[id].stmts.clone();
        let mut out = Vec::with_capacity(stmts.len());
        for (i, &s) in stmts.iter().enumerate() {
            if !self.stmt(s, &mut st, &mut out) {
                // Nothing after `s` runs.
                out.extend_from_slice(&stmts[i + 1..]);
                self.f.seqs[id].stmts = out;
                return;
            }
        }
        let term = self.f.seqs[id].term.clone();
        for v in term_consumes(&self.f, &term) {
            self.consume(&mut st, v, &mut out);
        }
        self.settle(&mut st, &mut out);
        self.f.seqs[id].stmts = out;
        let to = match &term {
            Term::Yield(_) => yield_to,
            Term::Break { label, .. } => self.labels.get(label).copied(),
            // A loop leaves a pending view alone, so the head finds it as the entry left it.
            Term::Recur(_) | Term::Unreachable => None,
            Term::Return(_) | Term::Fail(_) | Term::Unwind | Term::Defect(..) => {
                self.balanced &= st.pending.is_empty();
                None
            }
        };
        if let Some(to) = to {
            self.joins[to].push(Edge {
                from: id,
                state: st,
            });
        }
    }

    /// Emits the statement into `out`, after the `dup`s it needs. Returns whether control goes on
    /// after it.
    fn stmt(&mut self, s: StmtId, st: &mut State, out: &mut Vec<StmtId>) -> bool {
        let stmt = self.f.stmts[s].clone();
        match &stmt {
            Stmt::Dup(v) => {
                let v = *v;
                if self.bases.view_base(v).is_some()
                    && !st.pending.contains(&v)
                    && !st.tokens.contains_key(&v)
                    && self.kept(st, v)
                {
                    st.pending.push(v);
                    self.moved = true;
                    self.f.rc_local_bases.insert(v);
                } else {
                    *st.tokens.entry(v).or_insert(0) += 1;
                    out.push(s);
                }
            }
            Stmt::Drop(v) => {
                if let Some(i) = st.pending.iter().position(|p| p == v) {
                    st.pending.remove(i);
                    self.removed += 1;
                } else {
                    self.consume(st, *v, out);
                    self.settle(st, out);
                    out.push(s);
                }
            }
            Stmt::Let {
                dst, dsts, value, ..
            } => {
                let mut consumed = Vec::new();
                value_uses(self.m, &self.f, value, &mut |v, mode| {
                    if mode == Mode::Consume {
                        consumed.push(v);
                    }
                });
                for v in consumed {
                    self.consume(st, v, out);
                }
                self.settle(st, out);
                out.push(s);
                let (fail, defect) = landings(&stmt);
                if let Some((error, body)) = fail {
                    let mut st = st.clone();
                    if counted(&self.f, error) {
                        st.tokens.insert(error, 1);
                    }
                    self.seq(body, st, None);
                }
                if let Some(body) = defect {
                    self.seq(body, st.clone(), None);
                }
                if let Some(d) = *dst
                    && counted(&self.f, d)
                    && !is_view(&self.f, value)
                {
                    st.tokens.insert(d, 1);
                }
                for &d in dsts {
                    if counted(&self.f, d) {
                        st.tokens.insert(d, 1);
                    }
                }
            }
            Stmt::If {
                dst, then, else_, ..
            } => {
                out.push(s);
                return self.arms(&[*then, *else_], None, *dst, st);
            }
            Stmt::Switch {
                dst,
                cases,
                default,
                ..
            } => {
                out.push(s);
                let arms: Vec<SeqId> = cases.iter().map(|c| c.body).chain(*default).collect();
                return self.arms(&arms, None, *dst, st);
            }
            Stmt::Block { dst, label, body } => {
                out.push(s);
                return self.arms(&[*body], Some(*label), *dst, st);
            }
            Stmt::Loop {
                dst,
                vars,
                inits,
                body,
            } => {
                for v in operand_vars(&self.f, &inits.iter().collect::<Vec<_>>()) {
                    self.consume(st, v, out);
                }
                self.settle(st, out);
                // The body may run again, so it must leave a pending view and its bases alone.
                let mut touched = FxHashSet::default();
                self.touched(*body, &mut touched);
                for v in st.pending.clone() {
                    if self.chain(v).any(|x| touched.contains(&x)) {
                        self.emit(st, v, out);
                    }
                }
                out.push(s);
                let mut inner = st.clone();
                for &v in vars {
                    if counted(&self.f, v) {
                        inner.tokens.insert(v, 1);
                    }
                }
                let slot = self.join_point();
                self.seq(*body, inner, Some(slot));
                return self.join(slot, *dst, st);
            }
            Stmt::Protect { .. } => {
                self.balanced = false;
                return false;
            }
        }
        true
    }

    fn arms(
        &mut self,
        arms: &[SeqId],
        label: Option<LabelId>,
        dst: Option<VarId>,
        st: &mut State,
    ) -> bool {
        let slot = self.join_point();
        if let Some(l) = label {
            self.labels.insert(l, slot);
        }
        for &arm in arms {
            self.seq(arm, st.clone(), Some(slot));
        }
        self.join(slot, dst, st)
    }

    fn join_point(&mut self) -> usize {
        self.joins.push(Vec::new());
        self.joins.len() - 1
    }

    /// The state after a compound statement. A view stays pending when it is on every edge; an edge
    /// where it is and another where it is not get the same count by a `dup` at the end of the
    /// former. Returns whether an edge reaches the end.
    fn join(&mut self, slot: usize, dst: Option<VarId>, st: &mut State) -> bool {
        let edges = std::mem::take(&mut self.joins[slot]);
        let Some(first) = edges.first() else {
            return false;
        };
        let pending: Vec<VarId> = first
            .state
            .pending
            .iter()
            .copied()
            .filter(|v| edges.iter().all(|e| e.state.pending.contains(v)))
            .collect();
        let mut after = None;
        for mut e in edges {
            let mut dups = Vec::new();
            for v in e.state.pending.clone() {
                if !pending.contains(&v) {
                    self.emit(&mut e.state, v, &mut dups);
                }
            }
            self.f.seqs[e.from].stmts.extend(dups);
            after.get_or_insert(e.state.tokens);
        }
        st.tokens = after.unwrap_or_default();
        st.pending = pending;
        if let Some(d) = dst
            && counted(&self.f, d)
        {
            st.tokens.insert(d, 1);
        }
        true
    }

    /// Takes a reference of `v`, which the next statement consumes.
    fn consume(&mut self, st: &mut State, v: VarId, out: &mut Vec<StmtId>) {
        if !st.tokens.contains_key(&v) && st.pending.contains(&v) {
            self.emit(st, v, out);
        }
        match st.tokens.get_mut(&v) {
            Some(1) => {
                st.tokens.remove(&v);
            }
            Some(n) => *n -= 1,
            None => self.balanced = false,
        }
    }

    /// Gives a reference to the pending views that nothing keeps alive any more.
    fn settle(&mut self, st: &mut State, out: &mut Vec<StmtId>) {
        for v in st.pending.clone() {
            if !self.kept(st, v) {
                self.emit(st, v, out);
            }
        }
    }

    /// Emits the `dup` of a pending view.
    fn emit(&mut self, st: &mut State, v: VarId, out: &mut Vec<StmtId>) {
        st.pending.retain(|&p| p != v);
        *st.tokens.entry(v).or_insert(0) += 1;
        out.push(self.f.stmts.alloc(Stmt::Dup(v)));
    }

    /// Whether a base of the view `v` keeps its value alive.
    fn kept(&self, st: &State, v: VarId) -> bool {
        self.bases.borrows_from_a_borrowed(v)
            || self
                .chain(v)
                .skip(1)
                .any(|base| st.tokens.contains_key(&base))
    }

    /// `v`, its base, the base of that, and so on.
    fn chain(&self, v: VarId) -> impl Iterator<Item = VarId> + '_ {
        std::iter::successors(Some(v), |&v| self.bases.view_base(v))
    }

    /// The variables a sequence takes, adds or releases a reference of.
    fn touched(&self, id: SeqId, out: &mut FxHashSet<VarId>) {
        let seq = &self.f.seqs[id];
        out.extend(term_consumes(&self.f, &seq.term));
        for &s in &seq.stmts {
            let stmt = &self.f.stmts[s];
            match stmt {
                Stmt::Dup(v) | Stmt::Drop(v) => {
                    out.insert(*v);
                }
                Stmt::Let { value, .. } => value_uses(self.m, &self.f, value, &mut |v, mode| {
                    if mode == Mode::Consume {
                        out.insert(v);
                    }
                }),
                Stmt::Loop { inits, .. } => {
                    out.extend(operand_vars(&self.f, &inits.iter().collect::<Vec<_>>()));
                }
                _ => {}
            }
            for c in children(stmt) {
                self.touched(c, out);
            }
        }
    }
}
