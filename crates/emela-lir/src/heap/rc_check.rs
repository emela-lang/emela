//! The reference counting balance check of the verifier (Heap IR at [`crate::Stage::RefCounted`]).
//!
//! Follows every path of a function, counting the references each `ref` variable owns under the
//! ownership rules of [`super::rc`]: a definition gives one (none for views and the borrowed
//! environment), `dup` adds one, `drop` and each consuming use take one. It reports a reference
//! taken that is not there, a borrowed use of a variable without a reference, references left when
//! leaving the function or a scope, and edges into a join point (the end of a compound statement,
//! a loop head) that bring different references.
//!
//! A view may be borrowed without a reference of its own while a variable of its base chain owns
//! one ([`Check::kept_by_a_base`]), but only when the view is in
//! [`Function::rc_local_bases`]: that set records the views whose `dup`/`drop` pair `opt::rc`'s
//! local-base rule removed because it proved the base stays alive for the whole region. A view
//! that is not in the set must own a reference, whether or not the local-base rule ran (it is
//! never marked when [`LirRules::rc_borrow`](crate::opt::LirRules::rc_borrow) is off), so reference
//! counting forgetting to give a view its reference is still reported.
//!
//! A `drop` that takes its value apart ([`Function::unpacks`](crate::ir::Function::unpacks)) gives
//! each variable it moves a slot to a reference, and defines the variable of the cell with one. The
//! `let` that writes into the cell ([`Function::reuse`](crate::ir::Function::reuse)) consumes that
//! variable, and a path without one must drop it.
//!
//! The ownership rules are shared with the pass, so a mistake in the rules themselves is not
//! caught here.

use rustc_hash::FxHashMap;

use super::rc::{
    Bases, Mode, borrowed_param, counted, is_view, landings, suspend_saved, term_consumes_in,
    value_uses,
};
use crate::ir::{Function, LabelId, Module, Operand, SeqId, Stmt, SwitchOn, Term, VarId};

/// The messages of the imbalances found in the function.
pub(crate) fn check(m: &Module, f: &Function) -> Vec<String> {
    let mut c = Check {
        m,
        f,
        bases: Bases::new(f),
        scope: Vec::new(),
        slots: Vec::new(),
        labels: FxHashMap::default(),
        loop_inits: FxHashMap::default(),
        errors: Vec::new(),
    };
    let Some(body) = f.body else {
        return Vec::new();
    };
    let mut tokens = vec![0; f.vars.len()];
    let params: Vec<(VarId, i32)> = f
        .params
        .iter()
        .filter(|&&p| counted(f, p))
        .map(|&p| (p, i32::from(!borrowed_param(f, p))))
        .collect();
    for &(p, n) in &params {
        tokens[ix(p)] = n;
        c.scope.push(p);
    }
    c.seq(body, tokens, None, None, None);
    c.errors
}

fn ix<T>(id: la_arena::Idx<T>) -> usize {
    u32::from(id.into_raw()) as usize
}

/// References per variable, by index.
type Tokens = Vec<i32>;

/// A join point: the end of a compound statement or a loop head.
struct Slot {
    /// The length of the scope at the statement: variables before it are outer.
    mark: usize,
    /// The references of the outer variables, set by the first edge (or the loop entry).
    expected: Option<Vec<i32>>,
}

struct Check<'a> {
    m: &'a Module,
    f: &'a Function,
    /// What keeps a value alive when the variable owns no reference
    /// ([`Bases::borrows_from_a_borrowed`](super::rc::Bases::borrows_from_a_borrowed)).
    bases: Bases,
    /// Counted variables in scope, in definition order.
    scope: Vec<VarId>,
    slots: Vec<Slot>,
    /// The slot of each block.
    labels: FxHashMap<LabelId, usize>,
    /// For each active borrowed loop variable, the init variable keeping its graph alive.
    loop_inits: FxHashMap<VarId, VarId>,
    errors: Vec<String>,
}

impl Check<'_> {
    fn name(&self, v: VarId) -> String {
        format!("{}%{}", self.f.vars[v].hint, ix(v))
    }

    fn error(&mut self, message: String) {
        self.errors.push(message);
    }

    fn define(&mut self, tokens: &mut Tokens, v: VarId, n: i32) {
        if counted(self.f, v) {
            tokens[ix(v)] = n;
            self.scope.push(v);
        }
    }

    fn take(&mut self, tokens: &mut Tokens, v: VarId, what: &str) {
        tokens[ix(v)] -= 1;
        if tokens[ix(v)] < 0 {
            let name = self.name(v);
            self.error(format!("{what} {name}, which owns no reference"));
            tokens[ix(v)] = 0;
        }
    }

    fn borrow(&mut self, tokens: &Tokens, v: VarId) {
        if tokens[ix(v)] >= 1 || self.kept_by_a_base(tokens, v) {
            return;
        }
        if self.kept_by_borrowed(tokens, v) {
            return;
        }
        let name = self.name(v);
        self.error(format!(
            "{name} is used without a reference (after its last one)"
        ));
    }

    /// Whether `v` is kept alive by a borrowed parameter or an active borrowed loop variable whose
    /// init still holds a reference.
    fn kept_by_borrowed(&self, tokens: &Tokens, v: VarId) -> bool {
        let mut cur = v;
        for _ in 0..=self.f.vars.len() {
            if let Some(&init) = self.loop_inits.get(&cur) {
                if tokens[ix(init)] > 0 {
                    return true;
                }
                cur = init;
                continue;
            }
            if !self.f.borrowed_loop_vars.contains(&cur)
                && self.bases.borrows_from_a_borrowed(cur)
                && self.bases.view_base(cur).is_none()
            {
                return true;
            }
            match self.bases.view_base(cur) {
                Some(base) => cur = base,
                None => return false,
            }
        }
        false
    }

    /// Whether the marked view `v` is kept alive by a reference a variable of its base chain owns:
    /// a view reads its value out of its base, so the base's reference is enough while the base
    /// holds it. `opt::rc`'s local-base rule removes the reference it gives a view when it proves
    /// the base stays alive for the whole region, and records that view in
    /// [`Function::rc_local_bases`](crate::ir::Function::rc_local_bases); only such a view may be
    /// borrowed without a reference. [`super::rc::Bases::view_base`] names the chain. Each use is
    /// checked separately, so a base released before a later use is still reported there.
    fn kept_by_a_base(&self, tokens: &Tokens, v: VarId) -> bool {
        if !self.f.rc_local_bases.contains(&v) {
            return false;
        }
        let mut cur = v;
        for _ in 0..self.f.vars.len() {
            match self.bases.view_base(cur) {
                Some(base) if tokens[ix(base)] > 0 => return true,
                Some(base) => cur = base,
                None => return false,
            }
        }
        false
    }

    /// Leaves to the slot (or out of the function with `None`) with the state.
    fn deliver(&mut self, slot: Option<usize>, tokens: &Tokens) {
        let mark = slot.map_or(0, |s| self.slots[s].mark);
        for i in mark..self.scope.len() {
            let v = self.scope[i];
            if tokens[ix(v)] != 0 {
                let name = self.name(v);
                let n = tokens[ix(v)];
                self.error(format!("{name} leaves its scope with {n} references"));
            }
        }
        let Some(s) = slot else {
            return;
        };
        let outer: Vec<i32> = self.scope[..mark].iter().map(|v| tokens[ix(*v)]).collect();
        match &self.slots[s].expected {
            None => self.slots[s].expected = Some(outer),
            Some(expected) => {
                let differ: Vec<VarId> = self.scope[..mark]
                    .iter()
                    .zip(expected.iter().zip(&outer))
                    .filter(|(_, (a, b))| a != b)
                    .map(|(v, _)| *v)
                    .collect();
                for v in differ {
                    let name = self.name(v);
                    self.error(format!(
                        "{name} has different references on the edges into a join point"
                    ));
                }
            }
        }
    }

    /// The state after a join point, or `None` if no edge reaches it.
    fn joined(&self, slot: usize, mut tokens: Tokens) -> Option<Tokens> {
        let s = &self.slots[slot];
        let expected = s.expected.as_ref()?;
        for (v, n) in self.scope[..s.mark].iter().zip(expected) {
            tokens[ix(*v)] = *n;
        }
        Some(tokens)
    }

    fn new_slot(&mut self) -> usize {
        self.slots.push(Slot {
            mark: self.scope.len(),
            expected: None,
        });
        self.slots.len() - 1
    }

    /// Checks the sequence from the state. `yield_to` and `head` are the slots of `yield` and
    /// `recur`.
    fn seq(
        &mut self,
        id: SeqId,
        tokens: Tokens,
        yield_to: Option<usize>,
        head: Option<usize>,
        loop_vars: Option<&[VarId]>,
    ) {
        self.seq_with(id, tokens, &[], yield_to, head, loop_vars);
    }

    /// [`Self::seq`] with variables defined at its start.
    fn seq_with(
        &mut self,
        id: SeqId,
        mut tokens: Tokens,
        defs: &[(VarId, i32)],
        yield_to: Option<usize>,
        head: Option<usize>,
        loop_vars: Option<&[VarId]>,
    ) {
        let mark = self.scope.len();
        for &(v, n) in defs {
            self.define(&mut tokens, v, n);
        }
        let f = self.f;
        let seq = &f.seqs[id];
        let mut state = Some(tokens);
        for &s in &seq.stmts {
            let Some(tokens) = state else {
                break;
            };
            state = self.stmt(s, tokens, head, loop_vars);
        }
        if let Some(mut tokens) = state {
            if let Term::Recur(args) = &seq.term
                && let Some(vars) = loop_vars
            {
                for (v, o) in vars.iter().zip(args) {
                    if let Operand::Var(x) = o
                        && counted(f, *x)
                    {
                        if f.borrowed_loop_vars.contains(v) {
                            self.borrow(&tokens, *x);
                        } else {
                            self.take(&mut tokens, *x, "the terminator consumes");
                        }
                    }
                }
            } else {
                let consumed = term_consumes_in(f, &seq.term, loop_vars);
                for v in consumed {
                    self.take(&mut tokens, v, "the terminator consumes");
                }
            }
            match &seq.term {
                Term::Yield(_) => self.deliver(yield_to, &tokens),
                Term::Break { label, .. } => {
                    let slot = self.labels.get(label).copied();
                    if slot.is_some() {
                        self.deliver(slot, &tokens);
                    }
                }
                Term::Recur(_) => {
                    if head.is_some() {
                        self.deliver(head, &tokens);
                    }
                }
                Term::Return(_) | Term::Fail(_) | Term::Unwind | Term::Defect(..) => {
                    self.deliver(None, &tokens)
                }
                Term::Unreachable => {}
            }
        }
        self.scope.truncate(mark);
    }

    fn stmt(
        &mut self,
        s: crate::ir::StmtId,
        mut tokens: Tokens,
        head: Option<usize>,
        loop_vars: Option<&[VarId]>,
    ) -> Option<Tokens> {
        let f = self.f;
        let stmt = &f.stmts[s];
        match stmt {
            Stmt::Let {
                dst, dsts, value, ..
            } => {
                let mut uses = Vec::new();
                value_uses(self.m, f, value, &mut |v, mode| uses.push((v, mode)));
                for &(v, mode) in &uses {
                    if mode == Mode::Consume {
                        self.take(&mut tokens, v, "a consuming use of");
                    }
                }
                // A constructor that writes into a cell consumes the variable of the cell.
                if let Some(&cell) = f.reuse.get(&s) {
                    self.take(&mut tokens, cell, "the reuse of");
                }
                for &(v, mode) in &uses {
                    if mode == Mode::Borrow {
                        self.borrow(&tokens, v);
                    }
                }
                let (fail, defect) = landings(stmt);
                if let Stmt::Let {
                    on_suspend: Some(_),
                    ..
                } = stmt
                {
                    // Suspended: the saved variables move into the frame, and nothing else may
                    // own a reference.
                    let mut t = tokens.clone();
                    for v in suspend_saved(f, stmt) {
                        self.take(&mut t, v, "a suspension edge saves");
                    }
                    self.deliver(None, &t);
                }
                if let Some((e, body)) = fail {
                    self.seq_with(body, tokens.clone(), &[(e, 1)], None, head, loop_vars);
                }
                if let Some(l) = defect {
                    self.seq(l, tokens.clone(), None, head, loop_vars);
                }
                if let Some(d) = dst {
                    let n = i32::from(!is_view(f, value));
                    self.define(&mut tokens, *d, n);
                }
                for &d in dsts {
                    self.define(&mut tokens, d, 1);
                }
                Some(tokens)
            }
            Stmt::Dup(v) => {
                tokens[ix(*v)] += 1;
                Some(tokens)
            }
            Stmt::Drop(v) => {
                self.take(&mut tokens, *v, "drop of");
                if let Some(unpack) = f.unpacks.get(&s) {
                    for &(_, x) in &unpack.moved {
                        tokens[ix(x)] += 1;
                    }
                    if let Some(cell) = unpack.cell {
                        self.define(&mut tokens, cell, 1);
                    }
                }
                Some(tokens)
            }
            Stmt::If {
                dst, then, else_, ..
            } => {
                let slot = self.new_slot();
                self.seq(*then, tokens.clone(), Some(slot), head, loop_vars);
                self.seq(*else_, tokens.clone(), Some(slot), head, loop_vars);
                self.after(slot, tokens, *dst)
            }
            Stmt::Switch {
                dst,
                on,
                cases,
                default,
            } => {
                let (SwitchOn::Tag(v) | SwitchOn::Lit(v)) = on;
                if counted(f, *v) {
                    self.borrow(&tokens, *v);
                }
                let slot = self.new_slot();
                for c in cases {
                    self.seq(c.body, tokens.clone(), Some(slot), head, loop_vars);
                }
                if let Some(d) = default {
                    self.seq(*d, tokens.clone(), Some(slot), head, loop_vars);
                }
                self.after(slot, tokens, *dst)
            }
            Stmt::Block { dst, label, body } => {
                let slot = self.new_slot();
                self.labels.insert(*label, slot);
                self.seq(*body, tokens.clone(), Some(slot), head, loop_vars);
                self.after(slot, tokens, *dst)
            }
            Stmt::Loop {
                dst,
                vars,
                inits,
                body,
            } => {
                let mut added_inits = Vec::new();
                for (v, o) in vars.iter().zip(inits) {
                    if let Operand::Var(x) = o
                        && counted(f, *x)
                    {
                        if f.borrowed_loop_vars.contains(v) {
                            self.borrow(&tokens, *x);
                            self.loop_inits.insert(*v, *x);
                            added_inits.push(*v);
                        } else {
                            self.take(&mut tokens, *x, "a loop's initial value consumes");
                        }
                    }
                }
                let exit = self.new_slot();
                let at_head = self.new_slot();
                let outer: Vec<i32> = self.scope.iter().map(|v| tokens[ix(*v)]).collect();
                self.slots[at_head].expected = Some(outer);
                let defs: Vec<(VarId, i32)> = vars
                    .iter()
                    .map(|&v| (v, i32::from(!f.borrowed_loop_vars.contains(&v))))
                    .collect();
                self.seq_with(
                    *body,
                    tokens.clone(),
                    &defs,
                    Some(exit),
                    Some(at_head),
                    Some(vars),
                );
                for v in added_inits {
                    self.loop_inits.remove(&v);
                }
                self.after(exit, tokens, *dst)
            }
            Stmt::Protect { .. } => {
                self.error("protect in reference-counted code".into());
                None
            }
        }
    }

    /// The state after a compound statement: the joined one, with its destination defined.
    fn after(&mut self, slot: usize, tokens: Tokens, dst: Option<VarId>) -> Option<Tokens> {
        let mut tokens = self.joined(slot, tokens)?;
        if let Some(d) = dst {
            self.define(&mut tokens, d, 1);
        }
        Some(tokens)
    }
}
