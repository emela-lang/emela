//! Loops over arrays without the tests that every turn repeats.
//!
//! `Array.get` and `Array.set` test their position, `Array.set` also tests whether anything else
//! holds the array, and `Int` arithmetic wraps. In a loop over an array these tests cost more than
//! the work, and the C compiler can neither remove them nor turn a loop with them into SIMD
//! instructions. Most of them say the same in every turn, or change in a way that is known before
//! the loop starts.
//!
//! This pass makes a second loop for the turns whose tests are known to hold, and leaves the old
//! loop to do the others. Before the new loop starts, a few checks decide how many turns that are.
//!
//! # Contract
//!
//! ```text
//! Rule ID: loop.array
//! Theory: loop versioning (index set splitting) with bounds-check elimination, over positions in
//!         a normal form modulo 2^32.
//! Equation: loop(j = a, c = x) { B(j, c) }
//!           -> loop(j' = a, c' = own x) {
//!                if j' < e { B'(j', c') } else { loop(j = j', c = c') { B(j, c) } } }
//!           where B' is B without the tests that hold for every j in a..e, and `e` and whether the
//!           plan holds at all (if not, e = a) are computed in front of the loop.
//! ```
//!
//! The new loop is placed in one of three ways, in all of which it runs whole turns from the first
//! one on, in order, and hands over between two turns:
//!
//! - *In front of the old loop* (`Pass::before`), as in the equation, when one region of the body
//!   starts every next turn. The old loop goes on where the new one stops.
//! - *In a region of the body* (`Pass::within`), when a loop holds the turns of a nest: its body
//!   chooses by its variables between the inner turn and the steps of the outer loops. The region
//!   of the inner turn runs all inner turns in a new loop and then goes back to the old one.
//! - *For `$Array.map_range(lo, hi, f)`* (`Pass::fill`), where `f` is written in place: a loop that
//!   writes what `f` returns into a new array. The builtin stays for a range that the checks turn
//!   down.
//!
//! ```text
//! Preconditions: the module is at `Stage::Flow`, before reference counting, so that the counts
//!                of what is copied come out right for each copy.
//! Postconditions: the module still verifies; `Array.set` and `$Array.load_unchecked` that the
//!                 pass did not reach are as before.
//! Preserves: evaluation order, results, failures and defects with their messages: a turn of the
//!            new loop runs the statements of the old one in the same order, without tests that
//!            would have held. Statements that move in front of the loop raise no defect and
//!            have no effect. An array that something else holds is copied before the new loop
//!            instead of at its first `Array.set`. That is no copy more, unless the first turn
//!            ends in a defect: the new loop runs at least one turn, and it takes an array for
//!            itself only if every other way through a turn writes it.
//! Deopt: a turn that does anything but compute (a call, a nested loop, a closure, a `switch`), a
//!        counter that does not move by the same constant in every turn, or a condition on the way
//!        whose end is not known before the loop, leaves the loop as it is. A position the plan
//!        does not cover keeps its test in the new loop.
//! Budget: a turn of at most `MAX_TURN` statements, and at most `MAX_GROWTH` new statements in a
//!         function.
//! Measures: `Stats::array_loops` (new loops), `Stats::array_fills` (of them, those for
//!           `map_range`), `Stats::array_loop_deopts` (loops over arrays left alone).
//! ```
//!
//! Which loop runs is decided at run time, by a test whose two sides give the same result and are
//! both fixed at compile time. `loop.unswitch` of the Core IR is the precedent.

mod plan;
mod poly;
mod turn;
mod write;

use emela_core::Builtin;
use rustc_hash::{FxHashMap, FxHashSet};

use super::Stats;
use crate::heap::compact;
use crate::ir::{
    Const, FnId, Function, Module, Operand, PrimOp, PrimTy, RuntimeOp, SeqId, Stage, Stmt, StmtId,
    Term, Value, VarId,
};
use plan::Plan;
use poly::{Atom, Cond, Poly};
use turn::{Defs, Role, Start, Turn, Way};
use write::{Fill, INT, Stmts, Writer, choose, define, held, int, like, prim, seq};

/// The most statements of a turn that is copied, those in nested sequences included: enough for
/// sixteen products of two elements with their tests.
const MAX_TURN: usize = 512;

/// The most statements that the pass adds to a function.
const MAX_GROWTH: usize = 4096;

/// Gives the loops over arrays of every function a second loop without the tests that hold.
///
/// The functions and their loops are visited in arena order. A changed function is rebuilt with
/// `heap::compact`.
pub(crate) fn run(m: &mut Module) -> Stats {
    assert_eq!(
        m.stage,
        Stage::Flow,
        "loops over arrays are rewritten before closure conversion"
    );
    let mut stats = Stats::default();
    let pure_externals = turn::pure_scalar_externals(m);
    let functions: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in functions {
        let f = &m.functions[id];
        let Some(body) = f.body else {
            continue;
        };
        if !f.stmts.iter().any(|(_, s)| is_about_arrays(s)) {
            continue;
        }
        let mut f = f.clone();
        if (Pass::new(&m.core, &mut f, body, &pure_externals)).run(&mut stats) {
            m.functions[id] = compact(&f);
            super::check_function(m, id);
        }
    }
    stats
}

fn is_about_arrays(s: &Stmt) -> bool {
    matches!(
        s,
        Stmt::Let {
            value: Value::Builtin {
                op: Builtin::ArrayLoadUnchecked
                    | Builtin::ArrayGetOr
                    | Builtin::ArraySet
                    | Builtin::ArrayMapRange
                    | Builtin::BytesGetOr
                    | Builtin::BytesLoadUnchecked,
                ..
            },
            ..
        }
    )
}

struct Pass<'a> {
    core: &'a emela_core::Module,
    f: &'a mut Function,
    body: SeqId,
    pure_externals: &'a [bool],
    defs: Defs,
    /// The sequence that holds each statement that the function had.
    holder: FxHashMap<StmtId, SeqId>,
    /// How often each variable that the function had is used.
    uses: FxHashMap<VarId, usize>,
    /// The loops and the calls of `$Array.map_range`, outer ones first.
    targets: Vec<StmtId>,
}

/// Where a new loop goes, with what it is made from.
struct Found {
    turn: Turn,
    plan: Plan,
    /// The slots whose array the new loop writes in place.
    in_place: Vec<usize>,
}

impl<'a> Pass<'a> {
    fn new(
        core: &'a emela_core::Module,
        f: &'a mut Function,
        body: SeqId,
        pure_externals: &'a [bool],
    ) -> Self {
        let defs = turn::definitions(f);
        let mut pass = Pass {
            core,
            f,
            body,
            pure_externals,
            defs,
            holder: FxHashMap::default(),
            uses: FxHashMap::default(),
            targets: Vec::new(),
        };
        pass.look(body);
        pass
    }

    fn look(&mut self, id: SeqId) {
        let old = self.f.seqs[id].clone();
        for s in old.stmts {
            self.holder.insert(s, id);
            turn::each_use(&self.f.stmts[s], |v| *self.uses.entry(v).or_default() += 1);
            let target = matches!(
                &self.f.stmts[s],
                Stmt::Loop { .. }
                    | Stmt::Let {
                        value: Value::Builtin {
                            op: Builtin::ArrayMapRange,
                            ..
                        },
                        ..
                    }
            );
            if target {
                self.targets.push(s);
            }
            for q in turn::nested(&self.f.stmts[s]) {
                self.look(q);
            }
        }
        old.term.operands().iter().for_each(|o| {
            if let Operand::Var(v) = o {
                *self.uses.entry(*v).or_default() += 1;
            }
        });
    }

    /// Rewrites what it can, and says whether that was anything.
    fn run(mut self, stats: &mut Stats) -> bool {
        let old = self.f.stmts.len();
        for target in std::mem::take(&mut self.targets) {
            if self.f.stmts.len() - old > MAX_GROWTH {
                break;
            }
            let made = match self.f.stmts[target].clone() {
                Stmt::Loop {
                    vars, inits, body, ..
                } => self.loop_(target, &vars, &inits, body, stats),
                _ => {
                    let filled = self.fill(target);
                    stats.array_fills += u32::from(filled);
                    u32::from(filled)
                }
            };
            stats.array_loops += made;
        }
        if self.f.stmts.len() == old {
            return false;
        }
        Sweep {
            f: self.f,
            old,
            used: FxHashSet::default(),
        }
        .sequence(self.body);
        true
    }

    /// Rewrites a loop, and returns how many new loops that made.
    fn loop_(
        &mut self,
        id: StmtId,
        vars: &[VarId],
        inits: &[Operand],
        body: SeqId,
        stats: &mut Stats,
    ) -> u32 {
        let mut all = Vec::new();
        turn::recurs(self.f, body, &mut all);
        let way = Way {
            stmts: Vec::new(),
            conds: Vec::new(),
            region: body,
        };
        let search = Search {
            core: self.core,
            f: self.f,
            pure_externals: self.pure_externals,
            defs: &self.defs,
            vars,
            inits,
            recurs: all.len(),
        };
        let found = search.regions(way);
        if found.is_empty() {
            stats.array_loop_deopts += u32::from(search.reads_arrays(body));
            return 0;
        }
        let made = found.len();
        for found in found {
            if found.turn.start.in_region {
                self.within(&found);
            } else {
                self.before(id, &found);
            }
        }
        made as u32
    }

    fn writer<'b>(&'b mut self, found: &'b Found) -> Writer<'b> {
        Writer::new(
            self.core,
            self.f,
            &self.defs,
            &found.turn,
            &found.plan,
            &found.in_place,
        )
    }

    /// Puts the new loop in front of the old one, which goes on where the new one stops.
    fn before(&mut self, id: StmtId, found: &Found) {
        let turn = &found.turn;
        let start = turn.counter_start();
        let mut w = self.writer(found);
        let entry = w.entry();
        let to_int = Value::Builtin {
            op: Builtin::Int64ToInt,
            args: vec![entry.end],
        };
        let mut yes = Vec::new();
        let end = define(w.f, &mut yes, "end", INT, to_int);
        let no = (vec![], start.clone());
        let ok = entry.ok;
        let end = choose(w.f, &mut w.before, "end", INT, ok.clone(), (yes, end), no);
        w.guard = Some(ok.clone());
        let vars = w.variables();
        let copy = w.turn();

        // The old loop starts with what the new one stops with.
        let mut rest = Vec::new();
        let mut now = vars[1..].iter();
        let mut inits = Vec::new();
        for (slot, value) in turn.start.values.iter().enumerate() {
            inits.push(match turn.roles[slot] {
                Role::Same => value.clone(),
                Role::Steps => w.moved(slot, Operand::Var(vars[0]), &mut rest),
                Role::Carried | Role::Opposite => {
                    Operand::Var(*now.next().expect("one for each carried/opposite slot"))
                }
            });
        }
        let mut front = std::mem::take(&mut w.before);
        let mut firsts = vec![start];
        for (slot, &v) in turn.loop_vars().zip(&vars[1..]) {
            let first = turn.start.values[slot].clone();
            firsts.push(if found.in_place.contains(&slot) {
                let held = held(self.f, v);
                let mut yes = Vec::new();
                let own = define(self.f, &mut yes, "own", held, own(first.clone()));
                let no = (vec![], first);
                choose(self.f, &mut front, "own", held, ok.clone(), (yes, own), no)
            } else {
                first
            });
        }

        let Stmt::Loop {
            dst, inits: old, ..
        } = &mut self.f.stmts[id]
        else {
            unreachable!("found in a loop")
        };
        *old = inits;
        let dst = *dst;
        let last = dst.map(|d| like(self.f, d));
        if let Stmt::Loop { dst, .. } = &mut self.f.stmts[id] {
            *dst = last;
        }
        rest.push(id);
        let rest = seq(self.f, rest, Term::Yield(last.map(Operand::Var)));
        let new = counted(self.f, dst, vars, firsts, end, copy, rest);
        front.push(new);
        self.replace(id, front);
    }

    /// Puts the new loop at the start of the region, and goes on with the old loop's turn after the
    /// last one of the new loop. The statements of the region stay for the turns that the new loop
    /// does not run.
    fn within(&mut self, found: &Found) {
        let turn = &found.turn;
        let start = turn.counter_start();
        let mut w = self.writer(found);
        let entry = w.entry();
        let mut front = std::mem::take(&mut w.before);
        let to_int = Value::Builtin {
            op: Builtin::Int64ToInt,
            args: vec![entry.end],
        };
        let end = define(w.f, &mut w.before, "end", INT, to_int);
        let vars = w.variables();
        let copy = w.turn();
        let mut fast = std::mem::take(&mut w.before);
        let mut after = Vec::new();
        let moved: Vec<Option<Operand>> = (0..turn.roles.len())
            .map(|slot| {
                (turn.roles[slot] == Role::Steps).then(|| w.moved(slot, end.clone(), &mut after))
            })
            .collect();
        fast.append(&mut w.before);

        let mut firsts = vec![start];
        let slot = turn.carried().next();
        if let Some(slot) = slot {
            let first = turn.start.values[slot].clone();
            firsts.push(if found.in_place.contains(&slot) {
                let held = held(self.f, vars[1]);
                define(self.f, &mut fast, "own", held, own(first))
            } else {
                first
            });
        }
        let last = vars.get(1).copied();
        let rest = seq(self.f, vec![], Term::Yield(last.map(Operand::Var)));
        let dst = last.map(|v| like(self.f, v));
        fast.push(counted(self.f, dst, vars, firsts, end, copy, rest));
        fast.extend(after);
        let args = moved.into_iter().enumerate().map(|(slot, moved)| {
            moved.unwrap_or_else(|| match turn.roles[slot] {
                Role::Carried => Operand::Var(dst.expect("the loop hands it on")),
                _ => turn.start.values[slot].clone(),
            })
        });
        let fast = seq(self.f, fast, Term::Recur(args.collect()));

        let old = seq(self.f, vec![], Term::Yield(None));
        front.push(self.f.stmts.alloc(Stmt::If {
            dst: None,
            cond: entry.ok,
            then: fast,
            else_: old,
        }));
        let region = &mut self.f.seqs[turn.way.region];
        region.stmts.splice(0..0, front);
    }

    /// Writes `$Array.map_range` of a function that is written in place as a loop. Whether it
    /// could.
    fn fill(&mut self, id: StmtId) -> bool {
        let Stmt::Let {
            dst: Some(dst),
            value: Value::Builtin { args, .. },
            ..
        } = self.f.stmts[id].clone()
        else {
            return false;
        };
        let [
            Operand::Const(Const::Int(lo @ 0..)),
            hi,
            Operand::Var(function),
        ] = args.as_slice()
        else {
            return false;
        };
        let Some(&made) = self.defs.get(function) else {
            return false;
        };
        let Stmt::Let {
            value: Value::Closure(c),
            ..
        } = &self.f.stmts[made]
        else {
            return false;
        };
        let (&[param], body) = (c.params.as_slice(), c.body) else {
            return false;
        };
        if c.suspends
            || !turn::holds_numbers(self.core, self.f.vars[dst].ty)
            || !turn::copies_seq(self.f, body, self.pure_externals, &mut MAX_TURN.clone())
            || !returns(self.f, body)
        {
            return false;
        }
        let range = (&args[0], hi);
        let (turn, known) = turn::read_call(self.core, self.f, &self.defs, param, body, range);
        let counter = Poly::atom(Atom::Counter);
        let mut facts = vec![Cond::le(Poly::constant(*lo), counter.clone())];
        facts.extend(known.clone().map(|hi| Cond::lt(counter, hi)));
        let Some(plan) = plan::plan(self.f, &turn, facts, &|_| false, true) else {
            return false;
        };
        let found = Found {
            turn,
            plan,
            in_place: Vec::new(),
        };
        let hi = hi.clone();
        let array = like(self.f, dst);
        let mut w = self.writer(&found);
        let ok = w.whole(hi.clone(), known.as_ref());
        let mut front = std::mem::take(&mut w.before);
        w.fill = Some(Fill {
            array: Operand::Var(array),
            lo: *lo,
        });
        let mut vars = w.variables();
        let copy = w.turn();
        let mut fast = std::mem::take(&mut w.before);
        let array_held = held(self.f, dst);
        let new = Value::Runtime {
            op: RuntimeOp::ArrayNew,
            args: vec![int(*lo), hi.clone()],
        };
        let new = define(self.f, &mut fast, "new", array_held, new);
        vars.push(array);
        let rest = seq(self.f, vec![], Term::Yield(Some(Operand::Var(array))));
        let firsts = vec![int(*lo), new];

        // The function is made where the builtin still needs it, if nothing else does.
        let mut slow = Vec::new();
        if self.uses.get(function) == Some(&1) && self.holder.contains_key(&made) {
            let holder = self.holder[&made];
            self.f.seqs[holder].stmts.retain(|s| *s != made);
            slow.push(made);
        }
        if matches!(ok, Operand::Const(Const::Bool(true))) {
            fast.push(counted(self.f, Some(dst), vars, firsts, hi, copy, rest));
            front.extend(fast);
        } else {
            let filled = like(self.f, dst);
            fast.push(counted(self.f, Some(filled), vars, firsts, hi, copy, rest));
            let fast = seq(self.f, fast, Term::Yield(Some(Operand::Var(filled))));
            let called = like(self.f, dst);
            if let Stmt::Let { dst, .. } = &mut self.f.stmts[id] {
                *dst = Some(called);
            }
            slow.push(id);
            let slow = seq(self.f, slow, Term::Yield(Some(Operand::Var(called))));
            front.push(self.f.stmts.alloc(Stmt::If {
                dst: Some(dst),
                cond: ok,
                then: fast,
                else_: slow,
            }));
        }
        self.replace(id, front);
        true
    }

    /// Puts the statements where the function had this one.
    fn replace(&mut self, id: StmtId, by: Stmts) {
        let stmts = &mut self.f.seqs[self.holder[&id]].stmts;
        let at = stmts.iter().position(|s| *s == id).expect("held there");
        stmts.splice(at..=at, by);
    }
}

/// The argument, held by nothing else.
fn own(array: Operand) -> Value {
    Value::Runtime {
        op: RuntimeOp::ArrayOwn,
        args: vec![array],
    }
}

/// `dst = loop(vars = firsts) { if counter < end { turn } else { rest } }`.
fn counted(
    f: &mut Function,
    dst: Option<VarId>,
    vars: Vec<VarId>,
    firsts: Vec<Operand>,
    end: Operand,
    turn: SeqId,
    rest: SeqId,
) -> StmtId {
    let mut body = Vec::new();
    let counter = Operand::Var(vars[0]);
    let more = prim(f, &mut body, PrimOp::Lt, PrimTy::I32, counter, end);
    let value = dst.map(|d| like(f, d));
    body.push(f.stmts.alloc(Stmt::If {
        dst: value,
        cond: more,
        then: turn,
        else_: rest,
    }));
    let body = seq(f, body, Term::Yield(value.map(Operand::Var)));
    f.stmts.alloc(Stmt::Loop {
        dst,
        vars,
        inits: firsts,
        body,
    })
}

/// Whether every way out of a body that is not a defect returns a value.
fn returns(f: &Function, id: SeqId) -> bool {
    fn leaves(f: &Function, id: SeqId, outermost: bool) -> bool {
        let seq = &f.seqs[id];
        let nested = |s: &StmtId| {
            turn::nested(&f.stmts[*s])
                .into_iter()
                .all(|q| leaves(f, q, false))
        };
        seq.stmts.iter().all(nested)
            && match &seq.term {
                Term::Return(vs) => !vs.is_empty(),
                Term::Defect(..) | Term::Unreachable => true,
                Term::Yield(_) => !outermost,
                _ => false,
            }
    }
    leaves(f, id, true)
}

/// The search for the regions of a loop's body that get a loop of their own.
struct Search<'a> {
    core: &'a emela_core::Module,
    f: &'a Function,
    pure_externals: &'a [bool],
    defs: &'a Defs,
    vars: &'a [VarId],
    inits: &'a [Operand],
    /// How many `recur`s the loop has.
    recurs: usize,
}

impl Search<'_> {
    /// The regions at the end of this way. The smallest ones that do: their conditions are tested
    /// before the new loop instead of in every turn.
    fn regions(&self, way: Way) -> Vec<Found> {
        let mut own = Vec::new();
        turn::recurs(self.f, way.region, &mut own);
        if own.is_empty() {
            return Vec::new();
        }
        if let Some((cond, then, else_)) = turn::tail_if(self.f, way.region) {
            let stmts = &self.f.seqs[way.region].stmts;
            let mut longer = way.clone();
            longer.stmts.extend(&stmts[..stmts.len() - 1]);
            let mut found = Vec::new();
            for (region, side) in [(then, true), (else_, false)] {
                let mut way = longer.clone();
                way.conds.push((cond.clone(), side));
                way.region = region;
                found.extend(self.regions(way));
            }
            if !found.is_empty() {
                return found;
            }
        }
        let in_region = own.len() != self.recurs;
        self.region(way, in_region).into_iter().collect()
    }

    fn region(&self, way: Way, in_region: bool) -> Option<Found> {
        let mut left = MAX_TURN;
        if !(way.stmts.iter()).all(|&s| turn::copies(self.f, s, self.pure_externals, &mut left))
            || !turn::copies_seq(self.f, way.region, self.pure_externals, &mut left)
        {
            return None;
        }
        let values = if in_region {
            self.vars.iter().map(|&v| Operand::Var(v)).collect()
        } else {
            self.inits.to_vec()
        };
        let start = Start {
            vars: self.vars.to_vec(),
            values,
            in_region,
        };
        let turn = turn::read(self.core, self.f, self.defs, &way, &start)?;
        if in_region
            && (turn.counter.is_none()
                || turn.roles.contains(&Role::Opposite)
                || turn.carried().count() > 1
                || turn.step != 1
                || !self.stays(turn.way.region)
                || turn.way.stmts.iter().any(|&s| self.writes(s)))
        {
            return None;
        }
        let in_place: Vec<usize> = turn
            .carried()
            .filter(|&slot| {
                plan::hands_on(&turn, slot)
                    && turn::holds_inline_values(self.core, self.f.vars[self.vars[slot]].ty)
                    && plan::written_in_place(self.f, &turn, slot)
            })
            .collect();
        let mut facts = Vec::new();
        if let Operand::Const(Const::Int(n)) = turn.counter_start() {
            facts.push(Cond::le(Poly::constant(n), Poly::atom(Atom::Counter)));
        }
        let plan = plan::plan(
            self.f,
            &turn,
            facts,
            &|slot| in_place.contains(&slot),
            false,
        )?;
        Some(Found {
            turn,
            plan,
            in_place,
        })
    }

    /// Whether the region never leaves the loop with a value: a loop inside it could not.
    fn stays(&self, id: SeqId) -> bool {
        match turn::tail_if(self.f, id) {
            Some((_, then, else_)) => self.stays(then) && self.stays(else_),
            None => !matches!(self.f.seqs[id].term, Term::Yield(_)),
        }
    }

    /// Whether the statement writes an array: the way runs once more in the new loop's first turn.
    fn writes(&self, id: StmtId) -> bool {
        let s = &self.f.stmts[id];
        let set = matches!(
            s,
            Stmt::Let {
                value: Value::Builtin {
                    op: Builtin::ArraySet,
                    ..
                },
                ..
            }
        );
        set || (turn::nested(s).into_iter())
            .any(|q| self.f.seqs[q].stmts.iter().any(|&s| self.writes(s)))
    }

    /// Whether a turn of the loop reads or writes an array, leaving nested loops out.
    fn reads_arrays(&self, id: SeqId) -> bool {
        self.f.seqs[id].stmts.iter().any(|&s| {
            let s = &self.f.stmts[s];
            is_about_arrays(s)
                || (!matches!(s, Stmt::Loop { .. })
                    && turn::nested(s).into_iter().any(|q| self.reads_arrays(q)))
        })
    }
}

/// Removes the statements that the pass made and nothing uses.
struct Sweep<'a> {
    f: &'a mut Function,
    /// How many statements the function had: the ones after them are new.
    old: usize,
    used: FxHashSet<VarId>,
}

impl Sweep<'_> {
    fn use_operand(&mut self, o: &Operand) {
        if let Operand::Var(v) = o {
            self.used.insert(*v);
        }
    }

    /// Every use of a variable comes after its definition in the sequence that defines it, or in a
    /// sequence nested there, so going backwards meets the uses first.
    fn sequence(&mut self, id: SeqId) {
        let old = self.f.seqs[id].clone();
        old.term.operands().iter().for_each(|o| self.use_operand(o));
        let mut kept: Stmts = Vec::new();
        for &s in old.stmts.iter().rev() {
            if self.is_new(s) && self.is_unused(s) {
                continue;
            }
            for q in turn::nested(&self.f.stmts[s]) {
                self.sequence(q);
            }
            turn::each_use(&self.f.stmts[s], |v| {
                self.used.insert(v);
            });
            kept.push(s);
        }
        kept.reverse();
        self.f.seqs[id].stmts = kept;
    }

    fn is_new(&self, s: StmtId) -> bool {
        s.into_raw().into_u32() as usize >= self.old
    }

    fn is_unused(&self, s: StmtId) -> bool {
        self.f.stmts[s]
            .dst()
            .is_none_or(|d| !self.used.contains(&d))
            && self.only_computes(s)
    }

    /// Whether the statement does nothing but compute values.
    fn only_computes(&self, s: StmtId) -> bool {
        match &self.f.stmts[s] {
            Stmt::Let { value, .. } => turn::is_removable(value),
            Stmt::If { then, else_, .. } => [then, else_].into_iter().all(|q| {
                let q = &self.f.seqs[*q];
                matches!(q.term, Term::Yield(_)) && q.stmts.iter().all(|&s| self.only_computes(s))
            }),
            _ => false,
        }
    }
}
