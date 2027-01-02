//! Explicit defect paths: defects and the cleanups of `protect` become ordinary control.
//!
//! A defect is passed back like a failure, along its own path, without exceptions or unwinding
//! tables. The runtime holds the pending defect (one slot per fiber); a function that raises one
//! (`runtime defect(msg)`) or gets one back from a call leaves with [`Term::Unwind`], and each call
//! that may come back with a pending defect has a landing (`on_defect { … }`) that runs instead of
//! the rest of the sequence. C and WASM emit a call's landing as a test of the pending slot after
//! the call (`if (pending) { …landing… }`), and `unwind` as a return of any value. The defect
//! does not travel with the return value like a failure does, so that functions that cannot fail
//! (nearly all of them) keep the shape of their return value.
//!
//! What the pass changes, in each function:
//!
//! - `defect(msg)` becomes `runtime defect(msg)` followed by `unwind`.
//! - Integer division and remainder by a divisor that is not a nonzero constant are preceded by a
//!   test that raises `division by zero` (spec 16.1); backends may then divide without checking.
//! - Every call that may raise a defect gets a landing that unwinds: direct calls to functions
//!   that may ([`Function::defects`], found by a fixpoint over the call graph), calls of function
//!   values and operations (the callee is unknown), and the builtins and concurrency operations
//!   listed in [`builtin_call_may_defect`] and [`fiber_may_defect`]. External functions (a host
//!   exception is a defect, `[ext.exception]`) and suspending functions always may.
//! - Failure edges get landings of their own ([`OnFail::Handle`]) that break to the block or fail
//!   the function.
//! - `protect { body } cleanup { c }` becomes a block of `body` in which a copy of `c` runs on
//!   every way out of `body`: before its final `yield`, before a `break` to a block outside it,
//!   before `return` and `fail` (including those of failure landings), and before the unwinding
//!   goes on. On the way out with a defect, the copy runs with the defect taken out of the pending
//!   slot (`runtime defect_take()`) and put back afterwards (`runtime defect_resume(d)`), so that
//!   the calls in the cleanup can raise and detect their own defects; a defect raised by the
//!   cleanup becomes a note of the first one (spec 14.4) and the unwinding goes on. A defect raised
//!   by the cleanup on another way out replaces that way out. The runtime is told when a release
//!   ended or raised one, and of which handler (`released`, `release_failed`, `release_raised`).
//!
//! # Where the copies of a cleanup are
//!
//! The ways out without a defect have a copy each, rather than one place with a variable telling
//! which: copying gives a plainer shape after reference counting, and cleanups are small (a call
//! of the release).
//!
//! The ways out with a defect go on in the same way whichever call raised it, so they share one
//! copy:
//!
//! ```text
//! block 'protect {
//!   block 'unwind {
//!     a = call f() on_defect { break 'unwind }
//!     b = call g() on_defect { break 'unwind }
//!     …c…
//!     break 'protect(b)
//!   }
//!   d = runtime defect_take()
//!   block 'cleanup { …c… }
//!   runtime defect_resume(d)
//!   unwind
//! }
//! ```
//!
//! The last `unwind` is a way out of the `protect` around this one, and so is each call in the
//! cleanup that may raise a defect. A copy per way out would therefore double, with each `protect`,
//! the copies of the ones around it, and their number would be exponential in the depth. A body with
//! a single way out with a defect has the copy there, without the blocks.

use emela_core::{Builtin, FiberOp, TypeId};
use rustc_hash::FxHashMap;

use super::copy::{Copier, empty_like};
use crate::ir::{
    Callee, Const, FnId, Function, LabelData, LabelId, Module, OnFail, Operand, PrimOp, PrimTy,
    RuntimeOp, Seq, SeqId, Stage, Stmt, StmtId, Term, Value, VarData, VarId,
};
use crate::repr::Repr;

/// Makes defects and cleanups explicit in every function, and sets
/// [`Function::defects`] on every function. The module must be at [`Stage::ClosuresConverted`];
/// it is at [`Stage::DefectsExplicit`] afterwards.
pub fn explicit_defects(m: &mut Module) {
    assert_eq!(
        m.stage,
        Stage::ClosuresConverted,
        "explicit defects run after closure conversion"
    );
    let flags = analyse(m);
    for (id, f) in m.functions.iter_mut() {
        f.defects = flags[ix(id)];
    }
    let ids: Vec<FnId> = m.functions.iter().map(|(id, _)| id).collect();
    for id in ids {
        let f = &m.functions[id];
        if f.body.is_none() {
            continue;
        }
        let new = Explicit::run(m, f);
        m.functions[id] = new;
    }
    m.stage = Stage::DefectsExplicit;
}

fn ix<T>(id: la_arena::Idx<T>) -> usize {
    u32::from(id.into_raw()) as usize
}

/// Whether the value may come back with a pending defect (from [`Stage::DefectsExplicit`], when
/// [`Function::defects`] is set).
pub(crate) fn may_defect(m: &Module, v: &Value) -> bool {
    match v {
        Value::Call {
            callee: Callee::Direct(f),
            ..
        } => m.functions[*f].defects,
        Value::Call { .. } => true,
        Value::Builtin { op, args } => builtin_call_may_defect(*op, args),
        Value::Fiber { op, .. } => fiber_may_defect(*op),
        Value::Runtime { op, .. } => runtime_may_defect(*op),
        _ => false,
    }
}

/// Whether the runtime operation may raise a defect: a suspension point delivers a pending
/// interruption as one (`[task.interrupt]`).
fn runtime_may_defect(op: RuntimeOp) -> bool {
    matches!(op, RuntimeOp::Point)
}

/// Whether this call of the builtin may raise a defect: [`builtin_may_defect`], except that a
/// shift raises one only for a negative amount (`[api.int]`), so a shift by a constant amount that
/// is not negative cannot. Backends rely on it: such a shift has no landing, so they emit it
/// without the test of the amount.
pub fn builtin_call_may_defect(op: Builtin, args: &[Operand]) -> bool {
    let shift = matches!(
        op,
        Builtin::IntShiftLeft
            | Builtin::IntShiftRight
            | Builtin::IntShiftRightUnsigned
            | Builtin::Int64ShiftLeft
            | Builtin::Int64ShiftRight
            | Builtin::Int64ShiftRightUnsigned
    );
    if shift && matches!(args.get(1), Some(Operand::Const(Const::Int(by))) if *by >= 0) {
        return false;
    }
    builtin_may_defect(op)
}

/// Whether the builtin may raise a defect.
pub fn builtin_may_defect(op: Builtin) -> bool {
    match op {
        // A negative shift amount (spec 7.5).
        Builtin::IntShiftLeft
        | Builtin::IntShiftRight
        | Builtin::IntShiftRightUnsigned
        | Builtin::Int64ShiftLeft
        | Builtin::Int64ShiftRight
        | Builtin::Int64ShiftRightUnsigned
        | Builtin::UInt8ShiftLeft
        | Builtin::UInt8ShiftRight
        | Builtin::UIntShiftLeft
        | Builtin::UIntShiftRight
        | Builtin::UInt64ShiftLeft
        | Builtin::UInt64ShiftRight
        // NaN, infinities and values out of the range of Int (spec 16.1).
        | Builtin::FloatFloor
        | Builtin::FloatCeil
        | Builtin::FloatRound
        | Builtin::FloatTruncate
        | Builtin::Panic
        | Builtin::Todo
        | Builtin::AssertFail
        // A position out of range (`[api.std.array]`).
        | Builtin::ArraySet
        // Calls the user's function once per element. A defect is not part of the function's
        // type, so a pure `f` can still raise one (spec 16), as it can through a closure call.
        | Builtin::ArrayMapRange => true,
        Builtin::StringLength
        | Builtin::StringByteSize
        | Builtin::StringAppend
        | Builtin::StringContains
        | Builtin::StringStartsWith
        | Builtin::StringEndsWith
        | Builtin::StringChars
        | Builtin::StringSplit
        | Builtin::StringJoin
        | Builtin::StringTrim
        | Builtin::StringCodePoints
        | Builtin::StringFromCodePoint
        // Only ASCII letters change case, so there is no case to reject. Allocation failure
        // aborts in the C runtime rather than being a defect (`[dyn.memory]`).
        | Builtin::StringAsciiLower
        | Builtin::StringAsciiUpper
        | Builtin::ArrayFromList
        | Builtin::ArrayToList
        | Builtin::ArrayFill
        | Builtin::ArraySize
        | Builtin::ArrayGet
        | Builtin::ArrayGetOr
        | Builtin::ArrayLoadUnchecked
        | Builtin::ArrayStoreUnchecked
        | Builtin::ArraySlice
        | Builtin::ArrayConcat
        | Builtin::BytesFromList
        | Builtin::BytesFromArray
        | Builtin::BytesToList
        | Builtin::BytesSize
        | Builtin::BytesGet
        | Builtin::BytesGetOr
        | Builtin::BytesLoadUnchecked
        | Builtin::BytesSlice
        | Builtin::BytesConcat
        | Builtin::BytesEncodeUtf8
        | Builtin::BytesDecodeValidUtf8
        | Builtin::StringUnitAt
        | Builtin::StringSliceUnits
        | Builtin::IntToString
        | Builtin::IntParse
        | Builtin::IntParseI64
        | Builtin::IntCheckedAdd
        | Builtin::IntCheckedSub
        | Builtin::IntBitAnd
        | Builtin::IntBitOr
        | Builtin::IntBitXor
        | Builtin::IntBitNot
        | Builtin::Int64FromInt
        | Builtin::Int64ToString
        | Builtin::Int64ToInt
        | Builtin::Int64BitAnd
        | Builtin::Int64BitOr
        | Builtin::Int64BitXor
        | Builtin::Int64BitNot
        | Builtin::Int64CheckedAdd
        | Builtin::Int64CheckedSub
        // The conversions are total or give `None`, and the arithmetic wraps or gives `None`.
        | Builtin::UInt8ToInt
        | Builtin::UInt8FromInt
        | Builtin::UInt8FromIntBits
        | Builtin::UInt8ToString
        | Builtin::UInt8Parse
        | Builtin::UInt8CheckedAdd
        | Builtin::UInt8CheckedSub
        | Builtin::UInt8BitAnd
        | Builtin::UInt8BitOr
        | Builtin::UInt8BitXor
        | Builtin::UInt8BitNot
        | Builtin::UIntToInt64
        | Builtin::UIntFromInt64
        | Builtin::UIntFromIntBits
        | Builtin::UIntToIntBits
        | Builtin::UIntToString
        | Builtin::UIntParse
        | Builtin::UIntCheckedAdd
        | Builtin::UIntCheckedSub
        | Builtin::UIntBitAnd
        | Builtin::UIntBitOr
        | Builtin::UIntBitXor
        | Builtin::UIntBitNot
        | Builtin::UInt64FromUInt
        | Builtin::UInt64ToUInt
        | Builtin::UInt64FromInt64
        | Builtin::UInt64ToInt64
        | Builtin::UInt64FromInt64Bits
        | Builtin::UInt64ToInt64Bits
        | Builtin::UInt64ToString
        | Builtin::UInt64Parse
        | Builtin::UInt64CheckedAdd
        | Builtin::UInt64CheckedSub
        | Builtin::UInt64BitAnd
        | Builtin::UInt64BitOr
        | Builtin::UInt64BitXor
        | Builtin::UInt64BitNot
        | Builtin::FloatToString
        | Builtin::FloatFromInt
        | Builtin::FloatParse
        | Builtin::Dbg
        | Builtin::Inspect
        | Builtin::CellNew
        | Builtin::CellGet
        | Builtin::CellSet
        | Builtin::FieldGet(_)
        | Builtin::FieldSet(_)
        | Builtin::ShowNested
        | Builtin::ShowString
        | Builtin::DebugPrint => false,
    }
}

/// Whether the concurrency operation may raise a defect in the current fiber.
pub fn fiber_may_defect(op: FiberOp) -> bool {
    // What `Capture` runs ends there, and so does what runs in other code. `CauseToString` calls the
    // `show` of the error.
    matches!(op, FiberOp::CauseRaise { .. } | FiberOp::CauseToString)
}

/// Whether an integer division or remainder needs a test for a zero divisor.
fn needs_zero_test(op: PrimOp, ty: PrimTy, args: &[Operand]) -> bool {
    matches!(op, PrimOp::Div | PrimOp::Rem)
        && matches!(
            ty,
            PrimTy::I32 | PrimTy::I64 | PrimTy::U8 | PrimTy::U32 | PrimTy::U64
        )
        && !matches!(
            args.get(1),
            Some(Operand::Const(Const::Int(n))) if *n != 0
        )
        && !matches!(
            args.get(1),
            Some(Operand::Const(Const::Int64(n))) if *n != 0
        )
}

/// Applies `visit` to every statement and terminator of the body, nested ones included.
pub(crate) fn visit(f: &Function, seq: SeqId, visit: &mut dyn FnMut(Option<&Stmt>, &Term)) {
    let s = &f.seqs[seq];
    for &id in &s.stmts {
        let stmt = &f.stmts[id];
        visit(Some(stmt), &Term::Unreachable);
        let mut inner = |q: SeqId| self::visit(f, q, visit);
        match stmt {
            Stmt::Let {
                value, on_defect, ..
            } => {
                match value {
                    Value::Closure(c) => inner(c.body),
                    Value::Call {
                        on_fail: Some(OnFail::Handle { body, .. }),
                        ..
                    }
                    | Value::Fiber {
                        on_fail: Some(OnFail::Handle { body, .. }),
                        ..
                    } => inner(*body),
                    _ => {}
                }
                if let Some(l) = on_defect {
                    inner(*l);
                }
            }
            Stmt::If { then, else_, .. } => {
                inner(*then);
                inner(*else_);
            }
            Stmt::Switch { cases, default, .. } => {
                for c in cases {
                    inner(c.body);
                }
                if let Some(d) = default {
                    inner(*d);
                }
            }
            Stmt::Loop { body, .. } | Stmt::Block { body, .. } => inner(*body),
            Stmt::Protect { body, cleanup, .. } => {
                inner(*body);
                inner(*cleanup);
            }
            Stmt::Dup(_) | Stmt::Drop(_) => {}
        }
    }
    visit(None, &s.term);
}

/// Which functions may come back with a pending defect: external and suspending ones, those that
/// raise one or divide by a variable, and those that make a call that may.
fn analyse(m: &Module) -> Vec<bool> {
    let n = m.functions.len();
    let mut flags = vec![false; n];
    let mut callees: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (id, f) in m.functions.iter() {
        let i = ix(id);
        let Some(body) = f.body else {
            flags[i] = true;
            continue;
        };
        // A const's wrapper may raise a defect even when its body has none: a self-reference, or
        // a defect remembered from the first reference (spec 5.6). Every caller needs a landing.
        let mut raises = f.suspends || f.constant;
        visit(f, body, &mut |stmt, term| match stmt {
            Some(Stmt::Let { value, .. }) => match value {
                Value::Call {
                    callee: Callee::Direct(g),
                    ..
                } => callees[i].push(ix(*g)),
                Value::Prim { op, ty, args } => raises |= needs_zero_test(*op, *ty, args),
                v => raises |= may_defect_without_flags(v),
            },
            Some(_) => {}
            None => raises |= matches!(term, Term::Defect(..) | Term::Unwind),
        });
        flags[i] = raises;
    }
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..n {
            if !flags[i] && callees[i].iter().any(|&g| flags[g]) {
                flags[i] = true;
                changed = true;
            }
        }
    }
    flags
}

/// [`may_defect`] for values other than direct calls.
fn may_defect_without_flags(v: &Value) -> bool {
    match v {
        Value::Call {
            callee: Callee::Direct(_),
            ..
        } => false,
        Value::Call { .. } => true,
        Value::Builtin { op, args } => builtin_call_may_defect(*op, args),
        Value::Fiber { op, .. } => fiber_may_defect(*op),
        Value::Runtime { op, .. } => runtime_may_defect(*op),
        _ => false,
    }
}

/// What encloses the code being rebuilt, innermost last.
enum Encl {
    /// The body of a `protect`.
    Protect {
        /// The cleanup, a sequence of the source function.
        cleanup: SeqId,
        /// The sequences that leave the body with the defect pending. They get their cleanup and
        /// their terminators when the body is done ([`Explicit::unwind_through`]).
        unwinds: Vec<SeqId>,
    },
    /// A cleanup running on the way out with a defect, which was taken into this variable.
    Stash(VarId),
    /// The release of a handler, running on the way out with the defect of the variable, if any. A
    /// defect that leaves it is one of the release.
    Release(Option<VarId>, ReleaseOf),
}

/// What the cleanup of a release says about it ([`RuntimeOp::Release`]).
#[derive(Clone, Copy)]
struct ReleaseOf {
    /// The statement of the source function that names the handler.
    name: StmtId,
    /// Whether [`RuntimeOp::Hold`] follows.
    hold: bool,
}

/// Rebuilds one function.
struct Explicit<'a> {
    m: &'a Module,
    src: &'a Function,
    c: Copier<'a>,
    out: Function,
    stack: Vec<Encl>,
    /// The depth of `stack` at each block of the source function.
    depth: FxHashMap<LabelId, usize>,
}

impl<'a> Explicit<'a> {
    fn run(m: &'a Module, src: &'a Function) -> Function {
        let mut x = Explicit {
            m,
            src,
            c: Copier::new(src),
            out: empty_like(src),
            stack: Vec::new(),
            depth: FxHashMap::default(),
        };
        let params = src
            .params
            .iter()
            .map(|&p| x.c.fresh(&mut x.out, p))
            .collect();
        x.out.params = params;
        let body = src.body.expect("a function with a body");
        let body = x.seq(body, false);
        x.out.body = Some(body);
        x.out
    }

    fn let_(&mut self, dst: Option<VarId>, value: Value) -> StmtId {
        self.out.stmts.alloc(Stmt::Let {
            dst,
            dsts: Vec::new(),
            value,
            on_defect: None,
            on_suspend: None,
        })
    }

    fn runtime(&mut self, stmts: &mut Vec<StmtId>, op: RuntimeOp, args: Vec<Operand>) {
        let s = self.let_(None, Value::Runtime { op, args });
        stmts.push(s);
    }

    /// A sequence that runs the code `exit` puts before `term`.
    fn exit_seq(&mut self, from: usize, term: Term) -> SeqId {
        let mut stmts = Vec::new();
        self.exit(from, &mut stmts);
        self.out.seqs.alloc(Seq { stmts, term })
    }

    /// Rebuilds the sequence. `protect_top`: it is the body of a `protect`, so its `yield` leaves
    /// the innermost protect.
    fn seq(&mut self, id: SeqId, protect_top: bool) -> SeqId {
        let src = self.src;
        let seq = &src.seqs[id];
        let mut stmts = Vec::new();
        for &s in &seq.stmts {
            self.stmt(s, &mut stmts);
        }
        if let Term::Defect(msg, at) = &seq.term {
            let msg = self.c.operand(&mut self.out, msg);
            match at {
                Some(at) => self.runtime(
                    &mut stmts,
                    RuntimeOp::DefectAt,
                    vec![msg, Const::String(at.clone()).into()],
                ),
                None => self.runtime(&mut stmts, RuntimeOp::Defect, vec![msg]),
            }
            return self.unwinding(stmts);
        }
        let term = self.term(&seq.term, protect_top, &mut stmts);
        self.out.seqs.alloc(Seq { stmts, term })
    }

    /// Appends the cleanups run when leaving the enclosing statements from index `from` of the
    /// stack on without a defect, innermost first.
    fn exit(&mut self, from: usize, stmts: &mut Vec<StmtId>) {
        for i in (from..self.stack.len()).rev() {
            let Encl::Protect { cleanup, .. } = self.stack[i] else {
                unreachable!("only a defect leaves a cleanup");
            };
            let saved = self.stack.split_off(i);
            let release = self.release_of(cleanup);
            self.stack.extend(release.map(|r| Encl::Release(None, r)));
            let block = self.cleanup(cleanup);
            stmts.push(block);
            self.stack.truncate(i);
            if release.is_some_and(|r| r.hold) {
                self.runtime(stmts, RuntimeOp::Unhold, Vec::new());
            }
            self.stack.extend(saved);
        }
    }

    /// A sequence that runs `stmts` and leaves with the defect that is pending then.
    fn unwinding(&mut self, stmts: Vec<StmtId>) -> SeqId {
        let seq = self.out.seqs.alloc(Seq {
            stmts,
            term: Term::Unwind,
        });
        self.unwind(seq);
        seq
    }

    /// Makes the sequence, whose statements leave a defect pending, a way out of the innermost
    /// `protect`, or out of the function if there is none. It ends the cleanups that it is in first.
    fn unwind(&mut self, seq: SeqId) {
        let mut stmts = std::mem::take(&mut self.out.seqs[seq].stmts);
        for i in (0..self.stack.len()).rev() {
            match self.stack[i] {
                Encl::Protect {
                    ref mut unwinds, ..
                } => {
                    unwinds.push(seq);
                    break;
                }
                Encl::Stash(d) => {
                    self.runtime(&mut stmts, RuntimeOp::DefectResume, vec![d.into()]);
                }
                Encl::Release(d, r) => self.end_raised(d, r, &mut stmts),
            }
        }
        self.out.seqs[seq].stmts = stmts;
    }

    /// Appends what follows a defect raised by the release `r`, which ran with the defect `d` taken
    /// out, if any.
    fn end_raised(&mut self, d: Option<VarId>, r: ReleaseOf, stmts: &mut Vec<StmtId>) {
        let name = self.handler_name(r);
        match d {
            Some(d) => self.runtime(stmts, RuntimeOp::ReleaseFailed, vec![d.into(), name]),
            None => self.runtime(stmts, RuntimeOp::ReleaseRaised, vec![name]),
        }
        if r.hold {
            // `ReleaseFailed` / `ReleaseRaised` leaves the resulting defect pending; stash it so
            // `Unhold` (which calls `Rootstock.Scheduler.released`) does not immediately unwind on
            // it (#1336).
            let defect = self.take_defect(stmts);
            self.runtime(stmts, RuntimeOp::Unhold, Vec::new());
            self.runtime(stmts, RuntimeOp::DefectResume, vec![defect.into()]);
        }
    }

    fn take_defect(&mut self, stmts: &mut Vec<StmtId>) -> VarId {
        let d = self.out.vars.alloc(VarData {
            hint: "defect".into(),
            repr: Repr::Ref,
            ty: TypeId::ANY,
        });
        let take = self.let_(
            Some(d),
            Value::Runtime {
                op: RuntimeOp::DefectTake,
                args: Vec::new(),
            },
        );
        stmts.push(take);
        d
    }

    /// Runs the cleanup of a `protect`, no longer on the stack, on the ways out of its body with a
    /// defect, `unwinds`. `body` is the body that the block `label` is made of; gives the one it has
    /// with the cleanup.
    fn unwind_through(
        &mut self,
        label: LabelId,
        body: SeqId,
        cleanup: SeqId,
        unwinds: &[SeqId],
    ) -> SeqId {
        match *unwinds {
            [] => body,
            [only] => {
                self.defect_cleanup(cleanup, only);
                body
            }
            _ => {
                let unwind = self.out.labels.alloc(LabelData {
                    hint: "unwind".into(),
                });
                for &s in unwinds {
                    self.out.seqs[s].term = Term::Break {
                        label: unwind,
                        value: None,
                    };
                }
                let end = &mut self.out.seqs[body].term;
                if let Term::Yield(value) = end {
                    let value = value.take();
                    *end = Term::Break { label, value };
                }
                let block = self.out.stmts.alloc(Stmt::Block {
                    dst: None,
                    label: unwind,
                    body,
                });
                let seq = self.out.seqs.alloc(Seq {
                    stmts: vec![block],
                    term: Term::Unwind,
                });
                self.defect_cleanup(cleanup, seq);
                seq
            }
        }
    }

    /// Runs the cleanup at the end of the sequence, which a defect leaves, and goes on unwinding.
    fn defect_cleanup(&mut self, cleanup: SeqId, seq: SeqId) {
        let mut stmts = std::mem::take(&mut self.out.seqs[seq].stmts);
        let release = self.release_of(cleanup);
        let d = self.take_defect(&mut stmts);
        self.stack.push(match release {
            Some(r) => Encl::Release(Some(d), r),
            None => Encl::Stash(d),
        });
        let block = self.cleanup(cleanup);
        stmts.push(block);
        self.stack.pop();
        if let Some(r) = release.filter(|r| r.hold) {
            let name = self.handler_name(r);
            self.runtime(&mut stmts, RuntimeOp::Released, vec![d.into(), name]);
        }
        self.runtime(&mut stmts, RuntimeOp::DefectResume, vec![d.into()]);
        self.out.seqs[seq].stmts = stmts;
        self.unwind(seq);
    }

    /// The release that the cleanup of the source function is, if it is one.
    fn release_of(&self, cleanup: SeqId) -> Option<ReleaseOf> {
        let op = |s: Option<&StmtId>| match &self.src.stmts[*s?] {
            Stmt::Let {
                value: Value::Runtime { op, .. },
                ..
            } => Some(*op),
            _ => None,
        };
        let stmts = &self.src.seqs[cleanup].stmts;
        (op(stmts.first()) == Some(RuntimeOp::Release)).then(|| ReleaseOf {
            name: stmts[0],
            hold: op(stmts.get(1)) == Some(RuntimeOp::Hold),
        })
    }

    fn handler_name(&mut self, r: ReleaseOf) -> Operand {
        match &self.src.stmts[r.name] {
            Stmt::Let {
                value: Value::Runtime { args, .. },
                ..
            } => self.c.operand(&mut self.out, &args[0]),
            _ => unreachable!("the statement that names a release"),
        }
    }

    /// A copy of the cleanup, as a block without value.
    fn cleanup(&mut self, cleanup: SeqId) -> StmtId {
        let label = self.out.labels.alloc(LabelData {
            hint: "cleanup".into(),
        });
        let body = self.seq(cleanup, false);
        self.out.stmts.alloc(Stmt::Block {
            dst: None,
            label,
            body,
        })
    }

    fn term(&mut self, t: &Term, protect_top: bool, stmts: &mut Vec<StmtId>) -> Term {
        let out = &mut self.out;
        match t {
            Term::Yield(v) => {
                let v = v.as_ref().map(|v| self.c.operand(out, v));
                if protect_top {
                    self.exit(self.stack.len() - 1, stmts);
                }
                Term::Yield(v)
            }
            Term::Return(vs) => {
                let vs = self.c.operands(out, vs);
                self.exit(0, stmts);
                Term::Return(vs)
            }
            Term::Fail(v) => {
                let v = self.c.operand(out, v);
                self.exit(0, stmts);
                Term::Fail(v)
            }
            Term::Break { label, value } => {
                let value = value.as_ref().map(|v| self.c.operand(out, v));
                let to = self.depth[label];
                let label = self.c.label(out, *label);
                self.exit(to, stmts);
                Term::Break { label, value }
            }
            Term::Recur(args) => Term::Recur(self.c.operands(out, args)),
            Term::Unreachable => Term::Unreachable,
            Term::Defect(..) => unreachable!("`seq` rebuilds a sequence that raises a defect"),
            Term::Unwind => unreachable!("unwinding is explicit only after this pass"),
        }
    }

    fn fresh_dst(&mut self, dst: Option<VarId>) -> Option<VarId> {
        dst.map(|d| self.c.fresh(&mut self.out, d))
    }

    fn stmt(&mut self, id: StmtId, stmts: &mut Vec<StmtId>) {
        let src = self.src;
        let stmt = match &src.stmts[id] {
            Stmt::Let {
                value:
                    Value::Runtime {
                        op: RuntimeOp::Release,
                        ..
                    },
                ..
            } => return,
            Stmt::Let {
                dst, dsts, value, ..
            } => {
                if let Value::Prim { op, ty, args } = value
                    && needs_zero_test(*op, *ty, args)
                {
                    self.zero_test(*ty, &args[1], stmts);
                }
                let mut plain = value.clone();
                let on_fail = match &mut plain {
                    Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } => on_fail.take(),
                    _ => None,
                };
                let mut value = self.c.value(&mut self.out, &plain);
                if let Some(edge) = on_fail {
                    let handle = self.landing(edge);
                    if let Value::Call { on_fail, .. } | Value::Fiber { on_fail, .. } = &mut value {
                        *on_fail = Some(handle);
                    }
                }
                let on_defect = may_defect(self.m, &value).then(|| self.unwinding(Vec::new()));
                Stmt::Let {
                    dst: self.fresh_dst(*dst),
                    dsts: dsts
                        .iter()
                        .map(|&d| self.c.fresh(&mut self.out, d))
                        .collect(),
                    value,
                    on_defect,
                    on_suspend: None,
                }
            }
            Stmt::If {
                dst,
                cond,
                then,
                else_,
            } => {
                let cond = self.c.operand(&mut self.out, cond);
                let then = self.seq(*then, false);
                let else_ = self.seq(*else_, false);
                Stmt::If {
                    dst: self.fresh_dst(*dst),
                    cond,
                    then,
                    else_,
                }
            }
            Stmt::Switch {
                dst,
                on,
                cases,
                default,
            } => {
                let on = match on {
                    crate::ir::SwitchOn::Tag(v) => {
                        crate::ir::SwitchOn::Tag(self.c.var(&mut self.out, *v))
                    }
                    crate::ir::SwitchOn::Lit(v) => {
                        crate::ir::SwitchOn::Lit(self.c.var(&mut self.out, *v))
                    }
                };
                let cases = cases
                    .iter()
                    .map(|c| crate::ir::Case {
                        keys: c.keys.clone(),
                        body: self.seq(c.body, false),
                    })
                    .collect();
                let default = default.map(|d| self.seq(d, false));
                Stmt::Switch {
                    dst: self.fresh_dst(*dst),
                    on,
                    cases,
                    default,
                }
            }
            Stmt::Loop {
                dst,
                vars,
                inits,
                body,
            } => {
                let inits = self.c.operands(&mut self.out, inits);
                let vars = vars
                    .iter()
                    .map(|&v| self.c.fresh(&mut self.out, v))
                    .collect();
                let body = self.seq(*body, false);
                Stmt::Loop {
                    dst: self.fresh_dst(*dst),
                    vars,
                    inits,
                    body,
                }
            }
            Stmt::Block { dst, label, body } => {
                self.depth.insert(*label, self.stack.len());
                let new = self.c.fresh_label(&mut self.out, *label);
                let body = self.seq(*body, false);
                Stmt::Block {
                    dst: self.fresh_dst(*dst),
                    label: new,
                    body,
                }
            }
            Stmt::Dup(v) => Stmt::Dup(self.c.var(&mut self.out, *v)),
            Stmt::Drop(v) => Stmt::Drop(self.c.var(&mut self.out, *v)),
            Stmt::Protect { dst, body, cleanup } => {
                self.stack.push(Encl::Protect {
                    cleanup: *cleanup,
                    unwinds: Vec::new(),
                });
                let body = self.seq(*body, true);
                let Some(Encl::Protect { unwinds, .. }) = self.stack.pop() else {
                    unreachable!("the `protect` pushed above");
                };
                let label = self.out.labels.alloc(LabelData {
                    hint: "protect".into(),
                });
                let body = self.unwind_through(label, body, *cleanup, &unwinds);
                Stmt::Block {
                    dst: self.fresh_dst(*dst),
                    label,
                    body,
                }
            }
        };
        let s = self.out.stmts.alloc(stmt);
        stmts.push(s);
    }

    /// The landing of a failure edge.
    fn landing(&mut self, edge: OnFail) -> OnFail {
        let error = self.out.vars.alloc(VarData {
            hint: "e".into(),
            repr: Repr::Ref,
            ty: TypeId::ANY,
        });
        let body = match edge {
            OnFail::Break(l) => {
                let to = self.depth[&l];
                let label = self.c.label(&mut self.out, l);
                self.exit_seq(
                    to,
                    Term::Break {
                        label,
                        value: Some(error.into()),
                    },
                )
            }
            OnFail::Propagate => self.exit_seq(0, Term::Fail(error.into())),
            OnFail::Handle { .. } => unreachable!("failure landings come from this pass"),
        };
        OnFail::Handle { error, body }
    }

    /// `if divisor == 0 { runtime defect("division by zero"); unwind }`.
    fn zero_test(&mut self, ty: PrimTy, divisor: &Operand, stmts: &mut Vec<StmtId>) {
        let divisor = self.c.operand(&mut self.out, divisor);
        let zero = match ty {
            PrimTy::I64 | PrimTy::U64 => Const::Int64(0),
            _ => Const::Int(0),
        };
        let z = self.out.vars.alloc(VarData {
            hint: "zero".into(),
            repr: Repr::I32,
            ty: TypeId::BOOL,
        });
        let test = self.let_(
            Some(z),
            Value::Prim {
                op: PrimOp::Eq,
                ty,
                args: vec![divisor, zero.into()],
            },
        );
        stmts.push(test);
        let mut raise = Vec::new();
        self.runtime(
            &mut raise,
            RuntimeOp::Defect,
            vec![Const::String("division by zero".into()).into()],
        );
        let then = self.unwinding(raise);
        let else_ = self.out.seqs.alloc(Seq {
            stmts: Vec::new(),
            term: Term::Yield(None),
        });
        let s = self.out.stmts.alloc(Stmt::If {
            dst: None,
            cond: z.into(),
            then,
            else_,
        });
        stmts.push(s);
    }
}
