//! Tests for the join rule of the `rc` cleanup: which paths count where control comes together
//! again between a `dup` and the `drop`s that give its reference back.
//!
//! An arm that gives the reference back and then leaves (the panicking arm of a bounds check)
//! reaches no join between the two, so the pair is removed. A path that gives the reference back
//! and comes back in between keeps it.
//!
//! Each test builds the Heap IR that reference counting emits (`dup` and `drop` explicit) and runs
//! the cleanup alone. The verifier checks the module before and after: its balance check follows
//! every path, so the near misses are functions whose references are right before the pass.

use crate::support;

use emela_core::{FnType, Roots, TypeId, monomorphize_from};
use emela_lir::opt::{LirRules, Options, Stats, run_heap_with};
use emela_lir::{
    Callee, CaseKey, Const, FnBuilder, FnId, LabelId, Module, OnFail, RuntimeOp, Stage, Stmt,
    SwitchOn, Term, Value, VarId, dump_function, from_core, to_heap_with, verify,
};
use support::try_lower;

/// A module with the types the tests build.
struct Fixture {
    m: Module,
    /// `List[Int]`.
    list: TypeId,
    /// `(List[Int], Int)`.
    pair: TypeId,
    /// `fn() -> Int`, the type of the closure record a lifted function takes as its environment.
    thunk: TypeId,
}

impl Fixture {
    fn new() -> Self {
        let mut core = emela_core::Module::new();
        let list = core.list(TypeId::INT);
        let pair = core.tuple(vec![list, TypeId::INT]);
        let thunk = core.func(FnType {
            params: vec![],
            ret: TypeId::INT,
            fails: false,
            suspends: false,
            ev: false,
            uses: false,
            sets: None,
        });
        Fixture {
            m: Module::new(core),
            list,
            pair,
            thunk,
        }
    }

    /// `fn lifted(env, c: Bool, n: Int) -> Int`, which may fail and raise a defect and captures a
    /// list. `body` builds it from [`Names`].
    fn lifted(&mut self, body: impl FnOnce(&mut FnBuilder<'_>, Names)) -> FnId {
        let mut b = FnBuilder::new(&self.m.core, "lifted");
        b.set_ret(TypeId::INT).set_fails();
        let names = Names {
            list: self.list,
            env: b.param("env", self.thunk),
            c: b.param("c", TypeId::BOOL),
            n: b.param("n", TypeId::INT),
        };
        body(&mut b, names);
        let mut f = b.finish();
        f.env = Some(vec![self.list]);
        f.defects = true;
        self.m.add(f)
    }

    /// `fn g(p: List[Int]) -> Int`, which owns its argument.
    fn callee(&mut self) -> FnId {
        let mut b = FnBuilder::new(&self.m.core, "g");
        b.set_ret(TypeId::INT);
        let p = b.param("p", self.list);
        let h = last(&mut b, p);
        b.term(Term::Return(Some(h.into())));
        self.m.add(b.finish())
    }

    /// `fn h() -> Int fails`.
    fn failing(&mut self) -> FnId {
        let mut b = FnBuilder::new(&self.m.core, "h");
        b.set_ret(TypeId::INT).set_fails();
        b.term(Term::Return(Some(Const::Int(0).into())));
        self.m.add(b.finish())
    }

    fn dump(&self, id: FnId) -> String {
        dump_function(&self.m, &self.m.functions[id])
    }

    fn verify(&self, when: &str) {
        if let Err(errors) = verify(&self.m) {
            let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
            panic!("invalid IR {when} the cleanup:\n{}", lines.join("\n"));
        }
    }

    /// Runs the cleanup alone, and verifies the module before and after it.
    fn run(&mut self) -> Stats {
        self.m.stage = Stage::RefCounted;
        self.verify("before");
        let stats = run_heap_with(
            &mut self.m,
            Options {
                rules: LirRules {
                    rc_cleanup: true,
                    rc_borrow: true,
                    ..LirRules::none()
                },
            },
        );
        self.verify("after");
        stats
    }

    /// The cleanup removes one pair, the only one of the function: nothing is counted any more.
    #[track_caller]
    fn assert_removed(&mut self, id: FnId) {
        let stats = self.run();
        let text = self.dump(id);
        assert_eq!(stats.rc_pairs, 1, "{stats:?}\n{text}");
        assert!(!text.contains("dup"), "{text}");
        assert!(!text.contains("drop"), "{text}");
    }

    /// The cleanup leaves the function as it is.
    #[track_caller]
    fn assert_left_alone(&mut self, id: FnId) {
        self.m.stage = Stage::RefCounted;
        let before = self.dump(id);
        let stats = self.run();
        assert_eq!(stats.rc_pairs, 0, "{stats:?}\n{}", self.dump(id));
        assert_eq!(self.dump(id), before);
    }
}

/// What the body of [`Fixture::lifted`] refers to.
#[derive(Clone, Copy)]
struct Names {
    /// `List[Int]`, the type of the capture.
    list: TypeId,
    env: VarId,
    c: VarId,
    n: VarId,
}

impl Names {
    /// `v = env_get env#0; dup v`: the captured list, and the reference that counting gives a view.
    fn captured(self, b: &mut FnBuilder<'_>) -> VarId {
        let v = b.assign(
            "v",
            self.list,
            Value::EnvGet {
                env: self.env,
                index: 0,
            },
        );
        b.stmt(Stmt::Dup(v));
        v
    }
}

/// `h = list_head v`: a use that only borrows.
fn head(b: &mut FnBuilder<'_>, v: VarId) -> VarId {
    b.assign("h", TypeId::INT, Value::ListHead(v))
}

/// `h = list_head v; drop v`: the last use.
fn last(b: &mut FnBuilder<'_>, v: VarId) -> VarId {
    let h = head(b, v);
    b.stmt(Stmt::Drop(v));
    h
}

/// `yield list_head(v)`.
fn yield_head(b: &mut FnBuilder<'_>, v: VarId) {
    let h = head(b, v);
    b.term(Term::Yield(Some(h.into())));
}

/// `return list_head(v)`, the last use of `v`.
fn return_last(b: &mut FnBuilder<'_>, v: VarId) {
    let h = last(b, v);
    b.term(Term::Return(Some(h.into())));
}

/// `r = if c { yield list_head(v) } else { … }`: a read behind a check.
fn checked(b: &mut FnBuilder<'_>, c: VarId, v: VarId, otherwise: impl FnOnce(&mut FnBuilder<'_>)) {
    let r = b.var("r", TypeId::INT);
    b.if_(Some(r), c, |b| yield_head(b, v), otherwise);
}

/// `runtime defect("out of range"); unwind`.
fn raise(b: &mut FnBuilder<'_>) {
    b.let_(
        None,
        Value::Runtime {
            op: RuntimeOp::Defect,
            args: vec![Const::String("out of range".into()).into()],
        },
    );
    b.term(Term::Unwind);
}

/// `fail boxed(n)`, an error of type `Any`.
fn fail(b: &mut FnBuilder<'_>, n: VarId) {
    let e = b.assign("e", TypeId::ANY, Value::Coerce(n));
    b.term(Term::Fail(e.into()));
}

/// A call of `g`, which owns its argument `v`.
fn give_away(b: &mut FnBuilder<'_>, g: FnId, v: VarId) -> VarId {
    b.assign(
        "a",
        TypeId::INT,
        Value::Call {
            callee: Callee::Direct(g),
            args: vec![v.into()],
            suspends: false,
            on_fail: None,
        },
    )
}

// ---------------------------------------------------------------------------------------------
// An arm that gives the reference back and leaves
// ---------------------------------------------------------------------------------------------

/// `dup v; if c { head(v) } else { drop v; defect; unwind }; …; drop v`: the bounds check of an
/// array read, twice. The arm out of range gives the reference back and leaves the function, so
/// only the arm in range reaches what follows.
#[test]
fn an_arm_that_raises_a_defect_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        for _ in 0..2 {
            checked(b, x.c, v, |b| {
                b.stmt(Stmt::Drop(v));
                raise(b);
            });
        }
        return_last(b, v);
    });
    fx.assert_removed(id);
}

/// The last use is itself behind a check: every arm gives the reference back, and one of them
/// leaves.
#[test]
fn a_checked_last_use_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        checked(b, x.c, v, |b| {
            b.stmt(Stmt::Drop(v));
            raise(b);
        });
        let r = b.var("r", TypeId::INT);
        b.if_(
            Some(r),
            x.c,
            |b| {
                let h = last(b, v);
                b.term(Term::Yield(Some(h.into())));
            },
            |b| {
                b.stmt(Stmt::Drop(v));
                raise(b);
            },
        );
        b.term(Term::Return(Some(r.into())));
    });
    fx.assert_removed(id);
}

#[test]
fn an_arm_that_returns_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        checked(b, x.c, v, |b| {
            b.stmt(Stmt::Drop(v));
            b.term(Term::Return(Some(x.n.into())));
        });
        return_last(b, v);
    });
    fx.assert_removed(id);
}

#[test]
fn an_arm_that_fails_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        checked(b, x.c, v, |b| {
            b.stmt(Stmt::Drop(v));
            fail(b, x.n);
        });
        return_last(b, v);
    });
    fx.assert_removed(id);
}

#[test]
fn an_arm_that_ends_unreachable_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        checked(b, x.c, v, |b| {
            b.stmt(Stmt::Drop(v));
            b.term(Term::Unreachable);
        });
        return_last(b, v);
    });
    fx.assert_removed(id);
}

/// The `dup` is inside the block that the arm leaves, so the end of the block is not between the
/// `dup` and its `drop`s.
#[test]
fn an_arm_that_breaks_out_of_a_block_around_the_dup_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let r = b.var("r", TypeId::INT);
        b.block(Some(r), "out", |b, out| {
            let v = x.captured(b);
            checked(b, x.c, v, |b| {
                b.stmt(Stmt::Drop(v));
                b.term(Term::Break {
                    label: out,
                    value: Some(x.n.into()),
                });
            });
            let h = last(b, v);
            b.term(Term::Yield(Some(h.into())));
        });
        b.term(Term::Return(Some(r.into())));
    });
    fx.assert_removed(id);
}

/// The `dup` is inside the loop, so the head of the loop is not between the `dup` and its `drop`s.
#[test]
fn an_arm_that_recurs_to_a_loop_around_the_dup_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let r = b.var("r", TypeId::INT);
        let i = b.var("i", TypeId::INT);
        b.loop_(Some(r), vec![(i, x.n.into())], |b| {
            let v = x.captured(b);
            checked(b, x.c, v, |b| {
                b.stmt(Stmt::Drop(v));
                b.term(Term::Recur(vec![Const::Int(0).into()]));
            });
            let h = last(b, v);
            b.term(Term::Yield(Some(h.into())));
        });
        b.term(Term::Return(Some(r.into())));
    });
    fx.assert_removed(id);
}

/// The arms of a `switch` follow the same rule.
#[test]
fn a_case_that_leaves_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        let zero = b.seq(|b| yield_head(b, v));
        let one = b.seq(|b| {
            b.stmt(Stmt::Drop(v));
            b.term(Term::Return(Some(x.n.into())));
        });
        let other = b.seq(|b| {
            b.stmt(Stmt::Drop(v));
            raise(b);
        });
        let r = b.var("r", TypeId::INT);
        b.switch(
            Some(r),
            SwitchOn::Lit(x.n),
            vec![
                (CaseKey::Lit(Const::Int(0)), zero),
                (CaseKey::Lit(Const::Int(1)), one),
            ],
            Some(other),
        );
        return_last(b, v);
    });
    fx.assert_removed(id);
}

/// The arm that leaves is below another statement of the arm that flows on.
#[test]
fn an_arm_that_leaves_from_a_nested_statement_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        b.if_(
            None,
            x.c,
            |b| {
                checked(b, x.c, v, |b| {
                    b.stmt(Stmt::Drop(v));
                    raise(b);
                });
                b.term(Term::Yield(None));
            },
            |b| b.term(Term::Yield(None)),
        );
        return_last(b, v);
    });
    fx.assert_removed(id);
}

/// `dup v; block L { if c { head(v) } else { drop v; break L }; head(v); drop v }`: the arm comes
/// back at the end of a block, but every path to that end has given the reference back.
#[test]
fn a_break_to_a_block_that_gives_the_reference_back_does_not_keep_the_pair() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        let r = b.var("r", TypeId::INT);
        b.block(Some(r), "read", |b, read| {
            checked(b, x.c, v, |b| {
                b.stmt(Stmt::Drop(v));
                b.term(Term::Break {
                    label: read,
                    value: Some(x.n.into()),
                });
            });
            let h = last(b, v);
            b.term(Term::Yield(Some(h.into())));
        });
        b.term(Term::Return(Some(r.into())));
    });
    fx.assert_removed(id);
}

/// A view of a view of a fresh local: the tuple keeps its reference until after the last use of
/// both views on every path, so neither view needs one.
#[test]
fn a_view_of_a_view_of_a_live_local_does_not_keep_its_pair() {
    let mut fx = Fixture::new();
    let id = view_of_a_view(&mut fx, false);
    let stats = fx.run();
    let text = fx.dump(id);
    assert_eq!(stats.rc_borrow_pairs, 2, "{stats:?}\n{text}");
    assert!(!text.contains("dup"), "{text}");
    // Both paths still release the tuple, and nothing else.
    assert_eq!(text.matches("drop").count(), 2, "{text}");
    assert_eq!(text.matches("drop root").count(), 2, "{text}");
}

/// `root = ([1, 2], 0); t = root.0; dup t; u = tail(t); dup u; drop t; if c { head(u) } else
/// { drop u; drop root; unwind }; …`: what counting emits for a view of a view of a local. With
/// `early`, the path that flows on releases the tuple before the last use of `u`, otherwise
/// after it.
fn view_of_a_view(fx: &mut Fixture, early: bool) -> FnId {
    let pair = fx.pair;
    fx.lifted(|b, x| {
        let one = b.assign(
            "one",
            x.list,
            Value::List {
                elems: vec![Const::Int(1).into(), Const::Int(2).into()],
                tail: None,
            },
        );
        let root = b.assign(
            "root",
            pair,
            Value::Tuple(vec![one.into(), Const::Int(0).into()]),
        );
        let t = b.assign(
            "t",
            x.list,
            Value::TupleGet {
                base: root,
                index: 0,
            },
        );
        b.stmt(Stmt::Dup(t));
        let u = b.assign("u", x.list, Value::ListTail(t));
        b.stmt(Stmt::Dup(u));
        b.stmt(Stmt::Drop(t));
        checked(b, x.c, u, |b| {
            b.stmt(Stmt::Drop(u));
            b.stmt(Stmt::Drop(root));
            raise(b);
        });
        if early {
            b.stmt(Stmt::Drop(root));
        }
        let h = last(b, u);
        if !early {
            b.stmt(Stmt::Drop(root));
        }
        b.term(Term::Return(Some(h.into())));
    })
}

// ---------------------------------------------------------------------------------------------
// Near misses
// ---------------------------------------------------------------------------------------------

/// The arm gives the reference back, takes it again and flows on: the end of the `if` is reached
/// both with the reference of the first `dup` and without it.
#[test]
fn an_arm_that_gives_back_and_flows_on_is_left_alone() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        checked(b, x.c, v, |b| {
            b.stmt(Stmt::Drop(v));
            b.stmt(Stmt::Dup(v));
            b.term(Term::Yield(Some(x.n.into())));
        });
        return_last(b, v);
    });
    fx.assert_left_alone(id);
}

/// The path that flows on gives the value to a function that owns it: the reference is needed.
#[test]
fn a_value_consumed_after_the_check_is_left_alone() {
    let mut fx = Fixture::new();
    let g = fx.callee();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        checked(b, x.c, v, |b| {
            b.stmt(Stmt::Drop(v));
            raise(b);
        });
        let a = give_away(b, g, v);
        b.term(Term::Return(Some(a.into())));
    });
    fx.assert_left_alone(id);
}

/// The arm that leaves gives the value away instead of giving its reference back.
#[test]
fn an_arm_that_consumes_the_value_and_leaves_is_left_alone() {
    let mut fx = Fixture::new();
    let g = fx.callee();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        checked(b, x.c, v, |b| {
            let a = give_away(b, g, v);
            b.term(Term::Return(Some(a.into())));
        });
        return_last(b, v);
    });
    fx.assert_left_alone(id);
}

/// A loop between the two runs again with the reference held.
#[test]
fn a_loop_in_between_is_left_alone() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        let i = b.var("i", TypeId::INT);
        b.loop_(None, vec![(i, x.n.into())], |b| {
            b.if_(
                None,
                x.c,
                |b| b.term(Term::Recur(vec![Const::Int(0).into()])),
                |b| {
                    checked(b, x.c, v, |b| {
                        b.stmt(Stmt::Drop(v));
                        raise(b);
                    });
                    b.term(Term::Yield(None));
                },
            );
            b.term(Term::Yield(None));
        });
        return_last(b, v);
    });
    fx.assert_left_alone(id);
}

/// `dup v; loop { if c { head(v) } else { drop v; dup v; recur } }; …`: the arm does not go on
/// after the `if`, but at the head of a loop where control arrives from above with the reference
/// of the first `dup`.
#[test]
fn a_recur_to_a_loop_in_between_is_left_alone() {
    let mut fx = Fixture::new();
    let id = fx.lifted(|b, x| {
        let v = x.captured(b);
        let i = b.var("i", TypeId::INT);
        b.loop_(None, vec![(i, x.n.into())], |b| {
            checked(b, x.c, v, |b| {
                b.stmt(Stmt::Drop(v));
                b.stmt(Stmt::Dup(v));
                b.term(Term::Recur(vec![Const::Int(0).into()]));
            });
            b.term(Term::Yield(None));
        });
        return_last(b, v);
    });
    fx.assert_left_alone(id);
}

/// `dup v; block L { … }; …`, where a path gets to the end of the block with the reference of the
/// `dup`. `inside` builds what comes before that end.
fn with_a_block_in_between(
    fx: &mut Fixture,
    inside: impl FnOnce(&mut FnBuilder<'_>, Names, VarId, LabelId),
) -> FnId {
    fx.lifted(|b, x| {
        let v = x.captured(b);
        b.block(None, "between", |b, between| {
            inside(b, x, v, between);
            b.term(Term::Yield(None));
        });
        return_last(b, v);
    })
}

/// `drop v; dup v; break L`: a balanced way back to the end of a block, with the reference of
/// another `dup`.
fn come_back(b: &mut FnBuilder<'_>, v: VarId, label: LabelId) {
    b.stmt(Stmt::Drop(v));
    b.stmt(Stmt::Dup(v));
    b.term(Term::Break { label, value: None });
}

/// The arm does not go on after the `if`, but at the end of the block.
#[test]
fn a_break_to_a_block_in_between_is_left_alone() {
    let mut fx = Fixture::new();
    let id = with_a_block_in_between(&mut fx, |b, x, v, between| {
        checked(b, x.c, v, |b| come_back(b, v, between));
    });
    fx.assert_left_alone(id);
}

/// The same from below an arm that leaves the function: how the arm itself ends does not say where
/// its inner paths go.
#[test]
fn a_nested_break_to_a_block_in_between_is_left_alone() {
    let mut fx = Fixture::new();
    let id = with_a_block_in_between(&mut fx, |b, x, v, between| {
        checked(b, x.c, v, |b| {
            b.stmt(Stmt::Drop(v));
            b.if_(
                None,
                x.c,
                |b| {
                    b.stmt(Stmt::Dup(v));
                    b.term(Term::Break {
                        label: between,
                        value: None,
                    });
                },
                |b| b.term(Term::Yield(None)),
            );
            raise(b);
        });
    });
    fx.assert_left_alone(id);
}

/// The same from the landing of a call that fails.
#[test]
fn a_landing_that_breaks_to_a_block_in_between_is_left_alone() {
    let mut fx = Fixture::new();
    let h = fx.failing();
    let id = with_a_block_in_between(&mut fx, |b, _, v, between| {
        let error = b.var("e", TypeId::ANY);
        let body = b.seq(|b| {
            b.stmt(Stmt::Drop(error));
            come_back(b, v, between);
        });
        b.assign(
            "a",
            TypeId::INT,
            Value::Call {
                callee: Callee::Direct(h),
                args: vec![],
                suspends: false,
                on_fail: Some(OnFail::Handle { error, body }),
            },
        );
    });
    fx.assert_left_alone(id);
}

/// The path that flows on releases the tuple before the last use of the view `u` of the view `t`:
/// the reference of `u` is what keeps its value alive. The pair of `t` ends before that.
#[test]
fn a_view_of_a_view_of_a_released_local_is_left_alone() {
    let mut fx = Fixture::new();
    let id = view_of_a_view(&mut fx, true);
    let stats = fx.run();
    let text = fx.dump(id);
    assert_eq!(stats.rc_borrow_pairs, 1, "{stats:?}\n{text}");
    assert_eq!(text.matches("dup").count(), 1, "{text}");
    assert_eq!(text.matches("dup u").count(), 1, "{text}");
    assert_eq!(text.matches("drop u").count(), 2, "{text}");
}

// ---------------------------------------------------------------------------------------------
// Lowered programs
// ---------------------------------------------------------------------------------------------

/// Lowers a program with every default pass and takes it to the Heap IR.
fn lowered(src: &str) -> Module {
    let core =
        try_lower(&[("main.emel", src)], Roots::Exported).unwrap_or_else(|e| panic!("{e:#?}"));
    let roots: Vec<_> = core
        .functions
        .iter()
        .filter(|(_, f)| f.exported)
        .map(|(id, _)| id)
        .collect();
    let (mono, _) = monomorphize_from(&core, &roots);
    let mut m = from_core(mono).unwrap_or_else(|errors| {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("conversion errors:\n{}", lines.join("\n"));
    });
    to_heap_with(&mut m, true);
    if let Err(errors) = verify(&m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("invalid IR:\n{}", lines.join("\n"));
    }
    m
}

/// A map over an array whose function reads the captured array twice, each read with a panicking
/// arm: the function counts no reference, so the map counts none per element.
#[test]
fn a_map_that_reads_a_captured_array_twice_counts_no_reference() {
    let m = lowered(
        "\
import Std.Array
import Std.Array.{Array}

fn at(a: Array[Float], i: Int) -> Float {
  Array.get(a, i) match {
    Some(x) -> x
    None    -> panic(\"out of range\")
  }
}

fn twice(a: Array[Float], n: Int) -> Array[Float] {
  Array.from_list(List.map(List.range(0, n), |i| at(a, i) + at(a, i + 1)))
}

fn main() {
  a = Array.from_list([1.0, 2.0, 3.0])
  dbg(Array.size(twice(a, 2)))
}
",
    );
    let (_, f) = m
        .functions
        .iter()
        .find(|(_, f)| f.name.contains("twice$closure") || f.name.contains("main$closure"))
        .expect("the mapped function");
    let text = dump_function(&m, f);
    assert_eq!(text.matches("load_unchecked").count(), 2, "{text}");
    assert_eq!(text.matches("unwind").count(), 2, "{text}");
    assert!(!text.contains("dup"), "{text}");
    assert!(!text.contains("drop"), "{text}");
}
