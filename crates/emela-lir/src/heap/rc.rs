//! Reference counting (Perceus): `dup` and `drop` so that every owned reference is consumed
//! exactly once on every path.
//!
//! Who owns what (the ownership rules, shared with the verifier's balance check):
//!
//! - Only `ref` variables are counted. Constants (string literals) are static data the runtime
//!   marks as not counted, so they need nothing here.
//! - Owned when defined: parameters (owned-by-default calling convention), loop variables, the
//!   destinations of compound statements, the error of a failure landing, and the destinations of
//!   values that make a new reference (calls, `make`, `list`, `tuple`, `make_closure`, …).
//! - Borrowed: the environment parameter of a lifted function (the caller keeps the closure record
//!   alive for the call), and a parameter that borrow inference marks in
//!   [`Function::borrowed`](crate::ir::Function::borrowed) (the caller keeps its reference for the
//!   call; the callee only reads it). A borrowed parameter is never dropped; using it where a
//!   reference is consumed needs a `dup`. When a suspension edge saves it, it is owned after a
//!   `dup` at the start: a frame may keep it after the call returned suspended and the caller let
//!   its reference go.
//! - Views: `field`, `tuple_get`, `list_head`, `list_tail`, `env_get`, `ev_lookup`, `as_error`
//!   and `coerce` of a `ref` read a reference out of a value they borrow. Their destination owns
//!   nothing until a `dup` right after the statement, which the pass emits when the destination is
//!   used later: the base may be released before that use, and the view has to keep the value
//!   alive. A view whose base is a borrowed parameter (the environment of a lifted function, or a
//!   parameter borrow inference marks borrowed), or another such view, needs no reference for
//!   that, because the caller keeps the value alive for the whole call; [`crate::opt`]'s
//!   `rc_cleanup` removes the reference the pass gives it anyway, and [`super::rc_check`] accepts
//!   a borrow of such a view without one ([`Bases::borrows_from_a_borrowed`]).
//! - Consumed (ownership moves): the arguments of calls of functions, closure records and
//!   operations (their parameters are owned; the environment argument of a lifted function is the
//!   exception, below), the fields of `make`, the elements of `tuple` and `list`, the captures of
//!   `make_closure`, the table and handlers of `ev_extend`, the operations of `handler`, the
//!   argument of `runtime defect_resume`, the defect of `runtime release_failed` (and not the name
//!   of the handler), the initial values of loops, the values of `yield`, `break`, `return`, `fail`
//!   and `recur`, and the variables a suspension edge saves (moved into the frame). A call consumes
//!   its arguments however it comes back (value, failure, defect or suspended).
//! - Borrowed (the owner keeps it): the callee of `call_indirect` and the environment argument of
//!   a direct call of a lifted function (the closure record the call dispatches through, or would
//!   dispatch through), an argument passed at a parameter position the callee's `borrowed`
//!   signature marks borrowed, the handler of `call_op`, the arguments of external functions,
//!   builtins, `runtime` operations and concurrency operations (the runtime dups what it keeps),
//!   primitive operations, the base of views, and what `tag`, `list_is_empty`, `is_error` and
//!   `switch` look at. Builtins borrow so that the runtime written in C need not care about
//!   ownership, with two exceptions. A cell takes the value that is put in it (`CellNew`,
//!   `CellSet`), and so does a field that is written (`FieldSet`), as `make` takes its fields. `Array.set` consumes its array (the first argument). When the
//!   variable passed is not live after the call, the pass moves its reference into the call, so the
//!   runtime sees a count of 1 and updates the array in place (`[api.std.array]`); otherwise a
//!   `dup` before the call leaves the count above 1 and the runtime copies. The other arguments of
//!   `set` are borrowed. `$Array.store_unchecked` and `array_own`, which `opt::array_loops` makes
//!   of an `Array.set` in a loop, consume their array as well.
//!
//! Where the pass puts `dup` and `drop`, from liveness (a backward analysis over the structured
//! control, with a fixpoint at loops):
//!
//! - Before a statement or terminator, a `dup` for each consumption of a variable that is still
//!   needed afterwards (live after it on any path, including its failure and defect landings, or
//!   borrowed by the same statement), so that only the last use takes the reference.
//! - After a statement, a `drop` for each owned variable that is no longer live (as early as
//!   possible: right after its last use, or right after its definition if it is unused).
//! - At the start of a branch, a landing or a loop body, a `drop` for each owned variable that the
//!   branch does not use.
//! - Before a terminator, a `drop` for each owned variable not needed where it goes: after the
//!   statement it yields to or breaks out of, at the loop head for `recur`, nothing for `return`,
//!   `fail` and `unwind`. Every edge into a join point thus brings the same owned variables.
//!
//! - On a suspension edge, the saved variables are consumed. They are exactly the owned variables
//!   at that point (the state machine pass saves what is live on and what the value borrows), so
//!   nothing is dropped there, and the resumed function continues after the value owning what the
//!   uninterrupted one owns.
//!
//! No drop specialization or reuse yet, other than the in-place `Array.set`. Runs last.

use emela_core::Builtin;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ir::{
    Callee, FnId, Function, LabelId, Module, OnFail, Operand, RuntimeOp, SeqId, Stage, Stmt,
    StmtId, SwitchOn, Term, Value, VarId,
};
use crate::repr::Repr;

/// How a statement uses a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Takes one reference.
    Consume,
    /// Reads it; the reference stays with the owner.
    Borrow,
}

/// Whether the variable is counted (`ref`).
pub(crate) fn counted(f: &Function, v: VarId) -> bool {
    f.vars[v].repr == Repr::Ref
}

/// Whether the variable is a borrowed parameter: the environment of a lifted function, or a
/// parameter that borrow inference marks borrowed in
/// [`Function::borrowed`](crate::ir::Function::borrowed). A missing entry means owned (the
/// convention before borrow inference).
pub(crate) fn borrowed_param(f: &Function, v: VarId) -> bool {
    if f.env.is_some() && f.params.first() == Some(&v) {
        return true;
    }
    f.params
        .iter()
        .position(|&p| p == v)
        .is_some_and(|i| f.borrowed.get(i) == Some(&true))
}

/// The variable a view reads out of, if `v` is a view: the value it names lives in the base's
/// value, so it is alive exactly while the base is.
pub(crate) fn view_base(f: &Function, v: &Value) -> Option<VarId> {
    match v {
        Value::Field { base, .. } | Value::TupleGet { base, .. } => Some(*base),
        Value::ListHead(x) | Value::ListTail(x) => Some(*x),
        Value::EnvGet { env, .. } => Some(*env),
        Value::EvLookup { ev, .. } => Some(*ev),
        Value::AsError { error, .. } => Some(*error),
        Value::Coerce(x) if f.vars[*x].repr == Repr::Ref => Some(*x),
        _ => None,
    }
}

/// Whether the value reads a reference out of a value it borrows, so that its destination owns
/// nothing until a `dup`.
pub(crate) fn is_view(f: &Function, v: &Value) -> bool {
    view_base(f, v).is_some()
}

/// Whether a suspension edge of the function saves `v`: a frame may keep it after the call
/// returned suspended.
pub(crate) fn saved_by_a_frame(f: &Function, v: VarId) -> bool {
    f.stmts
        .iter()
        .any(|(_, s)| matches!(s, Stmt::Let { on_suspend: Some(e), .. } if e.saved.contains(&v)))
}

/// The borrowed parameters of a function when reference counting makes them owned: a suspension
/// frame may save one, so it is dup'd at the start and dropped like any other owned variable.
///
/// The environment of a lifted function is the original case; borrow inference extends the same
/// treatment to a parameter it marks borrowed when the function's own frame saves it.
pub(crate) fn owned_borrowed(f: &Function) -> Vec<VarId> {
    f.params
        .iter()
        .copied()
        .filter(|&p| borrowed_param(f, p) && saved_by_a_frame(f, p))
        .collect()
}

/// How the values of a function stay alive without their variable owning a reference: the
/// borrowed parameters (the closure record of a lifted function and what borrow inference proves
/// the caller keeps alive), and the bases of the views read out of them or out of anything else.
///
/// Built once per function; the reference counting pass, the balance check and `rc_cleanup` all
/// work from the same facts, so they agree on whether a variable can be borrowed.
pub(crate) struct Bases {
    /// The borrowed parameters that reference counting leaves borrowed (they are then not in
    /// [`owned_borrowed`]). The caller keeps the value alive for the whole call, so the parameter
    /// and the views read out of it can be borrowed at any point of the function and are never
    /// dropped.
    ///
    /// A parameter is absent when a frame may save it (`insert_rc` then dup's it at the start): it
    /// is owned like any other variable, and can be released before a view of it is last used,
    /// which is why reference counting gives each view a reference of its own.
    borrowed: FxHashSet<VarId>,
    /// The base of every counted view variable.
    views: FxHashMap<VarId, VarId>,
}

impl Bases {
    pub(crate) fn new(f: &Function) -> Self {
        let mut borrowed: FxHashSet<VarId> = f
            .params
            .iter()
            .copied()
            .filter(|&p| borrowed_param(f, p) && !saved_by_a_frame(f, p))
            .collect();
        borrowed.extend(f.borrowed_loop_vars.iter().copied());
        let mut views = FxHashMap::default();
        for (_, stmt) in f.stmts.iter() {
            let Stmt::Let {
                dst: Some(d),
                value,
                ..
            } = stmt
            else {
                continue;
            };
            if !counted(f, *d) {
                continue;
            }
            if let Some(base) = view_base(f, value) {
                views.insert(*d, base);
            }
        }
        Bases { borrowed, views }
    }

    /// Whether `v` borrows its value from a borrowed parameter: the parameter itself, or a view
    /// read out of it (directly, or through other views such as a field of a capture).
    pub(crate) fn borrows_from_a_borrowed(&self, v: VarId) -> bool {
        let mut cur = v;
        // A view's base is defined before it, so a chain is no longer than the variables of the
        // function.
        for _ in 0..=self.views.len() {
            if self.borrowed.contains(&cur) {
                return true;
            }
            match self.views.get(&cur) {
                Some(&base) => cur = base,
                None => return false,
            }
        }
        false
    }

    /// The base of `v`, if it is a view: the variable whose owner keeps its value alive.
    pub(crate) fn view_base(&self, v: VarId) -> Option<VarId> {
        self.views.get(&v).copied()
    }
}

/// Applies `use_` to every counted variable the value uses, with how it uses it.
pub(crate) fn value_uses(m: &Module, f: &Function, v: &Value, use_: &mut dyn FnMut(VarId, Mode)) {
    let each = |os: &[Operand], mode: Mode, use_: &mut dyn FnMut(VarId, Mode)| {
        for o in os {
            if let Operand::Var(x) = o
                && counted(f, *x)
            {
                use_(*x, mode);
            }
        }
    };
    let one = |x: VarId, mode: Mode, use_: &mut dyn FnMut(VarId, Mode)| {
        if counted(f, x) {
            use_(x, mode);
        }
    };
    match v {
        Value::Const(_) | Value::FnRef(_) => {}
        Value::Builtin {
            op: Builtin::ArraySet | Builtin::ArrayStoreUnchecked,
            args,
        } => {
            each(&args[..1], Mode::Consume, use_);
            each(&args[1..], Mode::Borrow, use_);
        }
        Value::Builtin {
            op: Builtin::CellNew,
            args,
        } => each(args, Mode::Consume, use_),
        Value::Builtin {
            op: Builtin::CellSet | Builtin::FieldSet(_),
            args,
        } => {
            each(&args[..1], Mode::Borrow, use_);
            each(&args[1..], Mode::Consume, use_);
        }
        Value::Prim { args, .. } | Value::Builtin { args, .. } | Value::Fiber { args, .. } => {
            each(args, Mode::Borrow, use_)
        }
        Value::Call { callee, args, .. } => {
            match callee {
                // The host calling convention is not described by a borrow signature.
                Callee::Direct(g) if m.functions[*g].external.is_some() => {
                    each(args, Mode::Borrow, use_);
                }
                Callee::Direct(g) => {
                    let callee = &m.functions[*g];
                    // A direct call of a lifted function passes its closure record as the
                    // environment, the first argument. The caller keeps that record alive for the
                    // call and releases it itself, exactly as it does for the record of an indirect
                    // call (whose callee it is), so it is borrowed. Closure devirtualisation
                    // (`crate::opt::devirt`) makes such calls; closure scalar replacement removes
                    // the environment of a record it took apart, so the calls it leaves have no
                    // environment (`crate::opt::closure_sra`).
                    let start = if callee.env.is_some() {
                        if let Some((env, _)) = args.split_first() {
                            each(std::slice::from_ref(env), Mode::Borrow, use_);
                        }
                        1
                    } else {
                        0
                    };
                    // Every other argument follows the callee's signature: a borrowed parameter
                    // keeps the caller's reference, an owned one takes it.
                    for (i, o) in args.iter().enumerate().skip(start) {
                        if let Operand::Var(x) = o
                            && counted(f, *x)
                        {
                            let mode = if callee.borrowed.get(i) == Some(&true) {
                                Mode::Borrow
                            } else {
                                Mode::Consume
                            };
                            use_(*x, mode);
                        }
                    }
                }
                Callee::Indirect(c) | Callee::Op { handler: c, .. } => {
                    one(*c, Mode::Borrow, use_);
                    each(args, Mode::Consume, use_);
                }
            }
        }
        Value::Make { args, .. } | Value::Tuple(args) => each(args, Mode::Consume, use_),
        Value::List { elems, tail } => {
            each(elems, Mode::Consume, use_);
            each(tail.as_slice(), Mode::Consume, use_);
        }
        Value::Field { base: x, .. }
        | Value::TupleGet { base: x, .. }
        | Value::ListHead(x)
        | Value::ListTail(x)
        | Value::EnvGet { env: x, .. }
        | Value::EvLookup { ev: x, .. }
        | Value::AsError { error: x, .. }
        | Value::Tag(x)
        | Value::ListIsEmpty(x)
        | Value::IsError { error: x, .. }
        | Value::Coerce(x) => one(*x, Mode::Borrow, use_),
        Value::Closure(c) => c.captures.iter().for_each(|&x| one(x, Mode::Consume, use_)),
        Value::MakeClosure { captures, .. } => {
            captures.iter().for_each(|&x| one(x, Mode::Consume, use_))
        }
        Value::EvExtend { base, bindings } => {
            base.iter().for_each(|&x| one(x, Mode::Consume, use_));
            bindings
                .iter()
                .for_each(|&(_, x)| one(x, Mode::Consume, use_));
        }
        Value::Handler { ops, .. } => ops.iter().for_each(|&x| one(x, Mode::Consume, use_)),
        // The defect taken out, and not the name of the handler.
        Value::Runtime {
            op: RuntimeOp::ReleaseFailed,
            args,
        } => {
            let (defect, name) = args.split_at(1);
            each(defect, Mode::Consume, use_);
            each(name, Mode::Borrow, use_);
        }
        Value::Runtime { op, args } => {
            let mode = match op {
                RuntimeOp::DefectResume | RuntimeOp::ArrayOwn => Mode::Consume,
                _ => Mode::Borrow,
            };
            each(args, mode, use_);
        }
    }
}

/// The counted variables among the operands, in order (each consumed once per occurrence).
pub(crate) fn operand_vars(f: &Function, os: &[&Operand]) -> Vec<VarId> {
    os.iter()
        .filter_map(|o| match o {
            Operand::Var(v) if counted(f, *v) => Some(*v),
            _ => None,
        })
        .collect()
}

/// The counted variables a terminator consumes, given the enclosing loop's parameters (if any).
/// Borrowed loop variables borrow their `recur` arguments rather than consuming them.
pub(crate) fn term_consumes_in(f: &Function, t: &Term, loop_vars: Option<&[VarId]>) -> Vec<VarId> {
    match t {
        Term::Recur(args) => {
            if let Some(vars) = loop_vars {
                vars.iter()
                    .zip(args)
                    .filter_map(|(v, o)| match o {
                        Operand::Var(x) if counted(f, *x) && !f.borrowed_loop_vars.contains(v) => {
                            Some(*x)
                        }
                        _ => None,
                    })
                    .collect()
            } else {
                operand_vars(f, &args.iter().collect::<Vec<_>>())
            }
        }
        _ => term_consumes(f, t),
    }
}

/// The values a terminator consumes (conservative when loop context is absent).
pub(crate) fn term_consumes(f: &Function, t: &Term) -> Vec<VarId> {
    match t {
        Term::Yield(v) | Term::Return(v) | Term::Break { value: v, .. } => {
            operand_vars(f, &v.iter().collect::<Vec<_>>())
        }
        Term::Fail(v) | Term::Defect(v, _) => operand_vars(f, &[v]),
        Term::Recur(args) => operand_vars(f, &args.iter().collect::<Vec<_>>()),
        Term::Unwind | Term::Unreachable => Vec::new(),
    }
}

/// The counted variables a terminator reads (both consumed and borrowed `recur` arguments).
pub(crate) fn term_uses(f: &Function, t: &Term) -> Vec<VarId> {
    term_consumes(f, t)
}

/// Counted loop initial values that must be kept alive across a loop because a borrowed loop
/// variable traverses their object graph.
fn borrowed_loop_inits(f: &Function, vars: &[VarId], inits: &[Operand]) -> Set {
    vars.iter()
        .zip(inits)
        .filter_map(|(v, init)| match init {
            Operand::Var(x) if counted(f, *x) && f.borrowed_loop_vars.contains(v) => Some(*x),
            _ => None,
        })
        .collect()
}

/// The landings of a let: the failure landing (with its error variable) and the defect landing.
pub(crate) fn landings(stmt: &Stmt) -> (Option<(VarId, SeqId)>, Option<SeqId>) {
    match stmt {
        Stmt::Let {
            value, on_defect, ..
        } => {
            let fail = match value {
                Value::Call {
                    on_fail: Some(OnFail::Handle { error, body }),
                    ..
                }
                | Value::Fiber {
                    on_fail: Some(OnFail::Handle { error, body }),
                    ..
                } => Some((*error, *body)),
                _ => None,
            };
            (fail, *on_defect)
        }
        _ => (None, None),
    }
}

/// The counted variables a let's suspension edge saves.
pub(crate) fn suspend_saved(f: &Function, stmt: &Stmt) -> Vec<VarId> {
    match stmt {
        Stmt::Let {
            on_suspend: Some(s),
            ..
        } => s.saved.iter().copied().filter(|&v| counted(f, v)).collect(),
        _ => Vec::new(),
    }
}

type Set = FxHashSet<VarId>;

/// Inserts `dup` and `drop` into every function. The module must be at
/// [`Stage::StateMachines`]; it is at [`Stage::RefCounted`] afterwards.
pub fn insert_rc(m: &mut Module) {
    assert_eq!(
        m.stage,
        Stage::StateMachines,
        "reference counting runs after the state machines are made"
    );
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        let f = &m.functions[id];
        if f.body.is_none() {
            continue;
        }
        let mut f = f.clone();
        Counter::run(m, &mut f);
        m.functions[id] = f;
    }
    m.stage = Stage::RefCounted;
}

fn sorted(set: &Set) -> Vec<VarId> {
    let mut vs: Vec<VarId> = set.iter().copied().collect();
    vs.sort_by_key(|v| v.into_raw());
    vs
}

struct Counter<'a> {
    m: &'a Module,
    /// The live variables at the start of each sequence (by index).
    live: Vec<Set>,
    /// The live outer variables at the head of each loop (by statement index).
    heads: FxHashMap<StmtId, Set>,
    /// The live variables after each block (by label), during the liveness analysis.
    after_label: FxHashMap<LabelId, Set>,
    /// The owned variables wanted after each block, during the rewrite.
    label_target: FxHashMap<LabelId, Set>,
}

fn ix<T>(id: la_arena::Idx<T>) -> usize {
    u32::from(id.into_raw()) as usize
}

impl<'a> Counter<'a> {
    fn run(m: &'a Module, f: &mut Function) {
        let mut c = Counter {
            m,
            live: vec![Set::default(); f.seqs.len()],
            heads: FxHashMap::default(),
            after_label: FxHashMap::default(),
            label_target: FxHashMap::default(),
        };
        let body = f.body.expect("a function with a body");
        let empty = Set::default();
        let live = c.live_seq(f, body, &empty, None, &empty);
        let mut owned: Set = f
            .params
            .iter()
            .copied()
            .filter(|&p| counted(f, p) && !borrowed_param(f, p))
            .collect();
        // A suspending function owns a borrowed parameter when a frame may keep it (see the module
        // documentation).
        let frame_owned: Vec<VarId> = owned_borrowed(f)
            .into_iter()
            .filter(|&p| live.contains(&p))
            .collect();
        owned.extend(frame_owned.iter().copied());
        c.seq(f, body, owned, &empty, None, None, &empty);
        // Inserted in parameter order: a reverse walk with `insert(0)` leaves them so.
        for &p in frame_owned.iter().rev() {
            let dup = f.stmts.alloc(Stmt::Dup(p));
            f.seqs[body].stmts.insert(0, dup);
        }
    }

    // Liveness.

    /// The counted variables a value uses.
    fn uses(&self, f: &Function, v: &Value) -> Vec<(VarId, Mode)> {
        let mut out = Vec::new();
        value_uses(self.m, f, v, &mut |x, mode| out.push((x, mode)));
        out
    }

    /// Computes and records the live variables at the start of the sequence. `yield_live`: live
    /// after the statement a `yield` goes to; `head`: live outer variables at the innermost loop
    /// head; `keep_alive`: initial values of enclosing borrowed loop variables that must stay live.
    fn live_seq(
        &mut self,
        f: &Function,
        id: SeqId,
        yield_live: &Set,
        head: Option<&Set>,
        keep_alive: &Set,
    ) -> Set {
        let seq = &f.seqs[id];
        let mut live: Set = match &seq.term {
            Term::Yield(_) => yield_live.clone(),
            Term::Break { label, .. } => self.after_label.get(label).cloned().unwrap_or_default(),
            Term::Recur(_) => head.cloned().unwrap_or_default(),
            _ => Set::default(),
        };
        live.extend(term_uses(f, &seq.term));
        live.extend(keep_alive.iter().copied());
        for &s in seq.stmts.iter().rev() {
            live = self.live_stmt(f, s, live, yield_live, head, keep_alive);
        }
        live.extend(keep_alive.iter().copied());
        self.live[ix(id)] = live.clone();
        live
    }

    /// The live variables before the statement, given those after it.
    fn live_stmt(
        &mut self,
        f: &Function,
        s: StmtId,
        mut after: Set,
        yield_live: &Set,
        head: Option<&Set>,
        keep_alive: &Set,
    ) -> Set {
        let stmt = &f.stmts[s];
        if let Some(d) = stmt.dst() {
            after.remove(&d);
        }
        match stmt {
            Stmt::Let { value, .. } => {
                let (fail, defect) = landings(stmt);
                if let Some((e, body)) = fail {
                    let mut l = self.live_seq(f, body, yield_live, head, keep_alive);
                    l.remove(&e);
                    after.extend(l);
                }
                if let Some(l) = defect {
                    after.extend(self.live_seq(f, l, yield_live, head, keep_alive));
                }
                after.extend(self.uses(f, value).into_iter().map(|(v, _)| v));
                after.extend(suspend_saved(f, stmt));
                after
            }
            Stmt::Dup(v) | Stmt::Drop(v) => {
                after.insert(*v);
                after
            }
            Stmt::If { then, else_, .. } => {
                let mut l = self.live_seq(f, *then, &after, head, keep_alive);
                l.extend(self.live_seq(f, *else_, &after, head, keep_alive));
                l
            }
            Stmt::Switch {
                on, cases, default, ..
            } => {
                let mut l = Set::default();
                for c in cases {
                    l.extend(self.live_seq(f, c.body, &after, head, keep_alive));
                }
                if let Some(d) = default {
                    l.extend(self.live_seq(f, *d, &after, head, keep_alive));
                }
                if let SwitchOn::Tag(v) | SwitchOn::Lit(v) = on
                    && counted(f, *v)
                {
                    l.insert(*v);
                }
                l
            }
            Stmt::Block { label, body, .. } => {
                self.after_label.insert(*label, after.clone());
                self.live_seq(f, *body, &after, head, keep_alive)
            }
            Stmt::Loop {
                vars, inits, body, ..
            } => {
                let borrowed_inits = borrowed_loop_inits(f, vars, inits);
                let mut inner_keep = keep_alive.clone();
                inner_keep.extend(borrowed_inits.iter().copied());
                let mut after_in = after.clone();
                after_in.extend(borrowed_inits.iter().copied());
                let mut h = inner_keep.clone();
                loop {
                    let mut l = self.live_seq(f, *body, &after_in, Some(&h), &inner_keep);
                    for v in vars {
                        l.remove(v);
                    }
                    l.extend(inner_keep.iter().copied());
                    if l == h {
                        break;
                    }
                    h = l;
                }
                self.heads.insert(s, h.clone());
                let mut l = h;
                l.extend(operand_vars(f, &inits.iter().collect::<Vec<_>>()));
                l
            }
            Stmt::Protect { .. } => unreachable!("no protect after the defect paths are explicit"),
        }
    }

    /// The live variables after each statement of the sequence (using the recorded liveness of
    /// nested sequences).
    fn afters(
        &self,
        f: &Function,
        id: SeqId,
        yield_live: &Set,
        head: Option<&Set>,
        keep_alive: &Set,
    ) -> Vec<Set> {
        let seq = &f.seqs[id];
        let mut live: Set = match &seq.term {
            Term::Yield(_) => yield_live.clone(),
            Term::Break { label, .. } => self.after_label.get(label).cloned().unwrap_or_default(),
            Term::Recur(_) => head.cloned().unwrap_or_default(),
            _ => Set::default(),
        };
        live.extend(term_uses(f, &seq.term));
        live.extend(keep_alive.iter().copied());
        let mut out = vec![Set::default(); seq.stmts.len()];
        for (i, &s) in seq.stmts.iter().enumerate().rev() {
            out[i] = live.clone();
            live = self.live_before(f, s, live);
            live.extend(keep_alive.iter().copied());
        }
        out
    }

    /// [`Self::live_stmt`] from the recorded liveness of nested sequences.
    fn live_before(&self, f: &Function, s: StmtId, mut after: Set) -> Set {
        let stmt = &f.stmts[s];
        if let Some(d) = stmt.dst() {
            after.remove(&d);
        }
        match stmt {
            Stmt::Let { value, .. } => {
                let (fail, defect) = landings(stmt);
                if let Some((e, body)) = fail {
                    let mut l = self.live[ix(body)].clone();
                    l.remove(&e);
                    after.extend(l);
                }
                if let Some(l) = defect {
                    after.extend(self.live[ix(l)].iter().copied());
                }
                after.extend(self.uses(f, value).into_iter().map(|(v, _)| v));
                after.extend(suspend_saved(f, stmt));
                after
            }
            Stmt::Dup(v) | Stmt::Drop(v) => {
                after.insert(*v);
                after
            }
            Stmt::If { then, else_, .. } => {
                let mut l = self.live[ix(*then)].clone();
                l.extend(self.live[ix(*else_)].iter().copied());
                l
            }
            Stmt::Switch {
                on, cases, default, ..
            } => {
                let mut l = Set::default();
                for c in cases {
                    l.extend(self.live[ix(c.body)].iter().copied());
                }
                if let Some(d) = default {
                    l.extend(self.live[ix(*d)].iter().copied());
                }
                if let SwitchOn::Tag(v) | SwitchOn::Lit(v) = on
                    && counted(f, *v)
                {
                    l.insert(*v);
                }
                l
            }
            Stmt::Block { body, .. } => self.live[ix(*body)].clone(),
            Stmt::Loop { inits, .. } => {
                let mut l = self.heads[&s].clone();
                l.extend(operand_vars(f, &inits.iter().collect::<Vec<_>>()));
                l
            }
            Stmt::Protect { .. } => unreachable!("no protect after the defect paths are explicit"),
        }
    }

    // Rewriting.

    fn new_stmt(f: &mut Function, s: Stmt, out: &mut Vec<StmtId>) {
        out.push(f.stmts.alloc(s));
    }

    /// Drops the owned variables not in `keep`.
    fn drop_except(f: &mut Function, owned: &mut Set, keep: &Set, out: &mut Vec<StmtId>) {
        let dead: Set = owned
            .iter()
            .filter(|v| !keep.contains(v))
            .copied()
            .collect();
        for v in sorted(&dead) {
            owned.remove(&v);
            Self::new_stmt(f, Stmt::Drop(v), out);
        }
    }

    /// The `dup`s for consuming `consumed` (one reference per occurrence) when the variables in
    /// `keep` must stay owned afterwards; takes the consumed references out of `owned`.
    fn consume(
        f: &mut Function,
        owned: &mut Set,
        consumed: &[VarId],
        keep: &dyn Fn(VarId) -> bool,
        out: &mut Vec<StmtId>,
    ) {
        let mut counts: Vec<(VarId, usize)> = Vec::new();
        for &v in consumed {
            match counts.iter_mut().find(|(x, _)| *x == v) {
                Some((_, k)) => *k += 1,
                None => counts.push((v, 1)),
            }
        }
        for (v, k) in counts {
            let give_up = owned.contains(&v) && !keep(v);
            let dups = if give_up { k - 1 } else { k };
            for _ in 0..dups {
                Self::new_stmt(f, Stmt::Dup(v), out);
            }
            if give_up {
                owned.remove(&v);
            }
        }
    }

    /// Rewrites the sequence entered with the owned variables `owned`. `yield_target`: the owned
    /// variables wanted after the statement a `yield` goes to (and its liveness for `afters`);
    /// `loop_target`: those wanted at the loop head; `loop_vars`: the enclosing loop's parameters.
    #[allow(clippy::too_many_arguments)]
    fn seq(
        &mut self,
        f: &mut Function,
        id: SeqId,
        mut owned: Set,
        yield_target: &Set,
        loop_target: Option<&Set>,
        loop_vars: Option<&[VarId]>,
        keep_alive: &Set,
    ) {
        let mut out = Vec::new();
        let live_in = self.live[ix(id)].clone();
        Self::drop_except(f, &mut owned, &live_in, &mut out);
        // Liveness after a yield is the yield target's liveness: the target set is exactly the
        // owned variables live there, so it serves as both.
        let afters = self.afters(f, id, yield_target, loop_target, keep_alive);
        let stmts = f.seqs[id].stmts.clone();
        for (i, &s) in stmts.iter().enumerate() {
            self.stmt(
                f,
                s,
                &mut owned,
                &afters[i],
                loop_target,
                loop_vars,
                keep_alive,
                &mut out,
            );
        }
        let term = f.seqs[id].term.clone();
        let target: Option<Set> = match &term {
            Term::Yield(_) => Some(yield_target.clone()),
            Term::Break { label, .. } => Some(self.label_target[label].clone()),
            Term::Recur(_) => Some(loop_target.cloned().unwrap_or_default()),
            Term::Return(_) | Term::Fail(_) | Term::Unwind | Term::Defect(..) => {
                Some(Set::default())
            }
            Term::Unreachable => None,
        };
        if let Some(target) = target {
            let consumed = term_consumes_in(f, &term, loop_vars);
            Self::consume(f, &mut owned, &consumed, &|v| target.contains(&v), &mut out);
            Self::drop_except(f, &mut owned, &target, &mut out);
        }
        f.seqs[id].stmts = out;
    }

    #[allow(clippy::too_many_arguments)]
    fn stmt(
        &mut self,
        f: &mut Function,
        s: StmtId,
        owned: &mut Set,
        after: &Set,
        loop_target: Option<&Set>,
        loop_vars: Option<&[VarId]>,
        keep_alive: &Set,
        out: &mut Vec<StmtId>,
    ) {
        let stmt = f.stmts[s].clone();
        let dst = stmt.dst().filter(|&d| counted(f, d));
        match &stmt {
            Stmt::Let { value, .. } => {
                let uses = self.uses(f, value);
                let (fail, defect) = landings(&stmt);
                // Live after the uses, on any way on.
                let mut live_on: Set = after.clone();
                if let Some(d) = dst {
                    live_on.remove(&d);
                }
                if let Some((e, body)) = fail {
                    live_on.extend(self.live[ix(body)].iter().copied().filter(|&v| v != e));
                }
                if let Some(l) = defect {
                    live_on.extend(self.live[ix(l)].iter().copied());
                }
                let borrowed: Set = uses
                    .iter()
                    .filter(|(_, m)| *m == Mode::Borrow)
                    .map(|(v, _)| *v)
                    .collect();
                let consumed: Vec<VarId> = uses
                    .iter()
                    .filter(|(_, m)| *m == Mode::Consume)
                    .map(|(v, _)| *v)
                    .collect();
                Self::consume(
                    f,
                    owned,
                    &consumed,
                    &|v| live_on.contains(&v) || borrowed.contains(&v),
                    out,
                );
                out.push(s);
                // The suspension edge moves exactly the owned variables into the frame.
                debug_assert!(
                    !matches!(
                        &stmt,
                        Stmt::Let {
                            on_suspend: Some(_),
                            ..
                        }
                    ) || suspend_saved(f, &stmt).into_iter().collect::<Set>() == *owned,
                    "a suspension edge of {} saves other variables than the owned ones",
                    f.name
                );
                if let Some((e, body)) = fail {
                    let mut entry = owned.clone();
                    entry.insert(e);
                    self.seq(
                        f,
                        body,
                        entry,
                        &Set::default(),
                        loop_target,
                        loop_vars,
                        keep_alive,
                    );
                }
                if let Some(l) = defect {
                    self.seq(
                        f,
                        l,
                        owned.clone(),
                        &Set::default(),
                        loop_target,
                        loop_vars,
                        keep_alive,
                    );
                }
                if let Some(d) = dst {
                    if !is_view(f, value) {
                        owned.insert(d);
                    } else if after.contains(&d) {
                        Self::new_stmt(f, Stmt::Dup(d), out);
                        owned.insert(d);
                    }
                }
            }
            Stmt::Dup(_) | Stmt::Drop(_) => out.push(s),
            Stmt::If { then, else_, .. } => {
                let target = self.target(owned, after, dst);
                self.seq(
                    f,
                    *then,
                    owned.clone(),
                    &target,
                    loop_target,
                    loop_vars,
                    keep_alive,
                );
                self.seq(
                    f,
                    *else_,
                    owned.clone(),
                    &target,
                    loop_target,
                    loop_vars,
                    keep_alive,
                );
                out.push(s);
                *owned = target;
                owned.extend(dst);
            }
            Stmt::Switch { cases, default, .. } => {
                let target = self.target(owned, after, dst);
                for c in cases {
                    self.seq(
                        f,
                        c.body,
                        owned.clone(),
                        &target,
                        loop_target,
                        loop_vars,
                        keep_alive,
                    );
                }
                if let Some(d) = default {
                    self.seq(
                        f,
                        *d,
                        owned.clone(),
                        &target,
                        loop_target,
                        loop_vars,
                        keep_alive,
                    );
                }
                out.push(s);
                *owned = target;
                owned.extend(dst);
            }
            Stmt::Block { label, body, .. } => {
                let target = self.target(owned, after, dst);
                self.label_target.insert(*label, target.clone());
                self.seq(
                    f,
                    *body,
                    owned.clone(),
                    &target,
                    loop_target,
                    loop_vars,
                    keep_alive,
                );
                out.push(s);
                *owned = target;
                owned.extend(dst);
            }
            Stmt::Loop {
                vars, inits, body, ..
            } => {
                let head = self.heads[&s].clone();
                let borrowed_inits = borrowed_loop_inits(f, vars, inits);
                let consumed: Vec<VarId> = vars
                    .iter()
                    .zip(inits)
                    .filter_map(|(v, o)| match o {
                        Operand::Var(x) if counted(f, *x) && !f.borrowed_loop_vars.contains(v) => {
                            Some(*x)
                        }
                        _ => None,
                    })
                    .collect();
                Self::consume(
                    f,
                    owned,
                    &consumed,
                    &|v| head.contains(&v) || borrowed_inits.contains(&v),
                    out,
                );
                Self::drop_except(f, owned, &head, out);
                let at_head = owned.clone();
                let mut after_in = after.clone();
                after_in.extend(borrowed_inits.iter().copied());
                let target = self.target(&at_head, &after_in, dst);
                let mut entry = at_head.clone();
                entry.extend(
                    vars.iter()
                        .copied()
                        .filter(|&v| counted(f, v) && !f.borrowed_loop_vars.contains(&v)),
                );
                let mut inner_keep = keep_alive.clone();
                inner_keep.extend(borrowed_inits.iter().copied());
                self.seq(
                    f,
                    *body,
                    entry,
                    &target,
                    Some(&at_head),
                    Some(vars),
                    &inner_keep,
                );
                out.push(s);
                *owned = target;
                owned.extend(dst);
            }
            Stmt::Protect { .. } => unreachable!("no protect after the defect paths are explicit"),
        }
        Self::drop_except(f, owned, after, out);
    }

    /// The owned variables wanted after a compound statement: those owned now that are live
    /// after it.
    fn target(&self, owned: &Set, after: &Set, dst: Option<VarId>) -> Set {
        owned
            .iter()
            .filter(|v| after.contains(v) && Some(**v) != dst)
            .copied()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::FnBuilder;
    use emela_core::TypeId;

    /// `runtime release_failed` takes the defect, and only reads the name of the handler. The
    /// lowering gives it a literal, which is not counted, so no program shows the difference.
    #[test]
    fn release_failed_borrows_the_name() {
        let m = Module::new(emela_core::Module::new());
        let mut b = FnBuilder::new(&m.core, "f");
        let defect = b.param("defect", TypeId::STRING);
        let name = b.param("name", TypeId::STRING);
        let f = b.finish();
        let value = Value::Runtime {
            op: RuntimeOp::ReleaseFailed,
            args: vec![Operand::Var(defect), Operand::Var(name)],
        };
        let mut uses = Vec::new();
        value_uses(&m, &f, &value, &mut |v, mode| uses.push((v, mode)));
        assert_eq!(uses, [(defect, Mode::Consume), (name, Mode::Borrow)]);
    }
}
