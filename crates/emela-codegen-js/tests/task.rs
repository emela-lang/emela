//! Tasks (spec chapter 11). Builds IR by hand, emits JS and runs it on node. Checks the order of
//! lines printed with the host's `console.log` and the result of `main`. The emitted JS is also
//! snapshotted with insta.

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;

use emela_codegen_js::{Options, RUNTIME, RUNTIME_FILE, RuntimeMode, emit_module};
use emela_core::build::*;
use emela_core::*;

use crate::scheduled;

/// Checks that the hand-built IR is well typed (`emela_core::verify`).
fn assert_well_typed(m: &Module) {
    if let Err(errors) = verify(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("ill-typed IR:\n{}", lines.join("\n"));
    }
}

/// Calls `main`, steps it with `$start` if it is a generator, and prints one result line. Like the
/// entry module (emela-driver), when the event loop empties, it unwinds with the
/// function `stalled` that `$start` returned.
///
/// - a value: `42` (a suspending main prints `async 42`); an error: `error: Oops`; a defect:
///   `defect: …`
/// - unwound while suspended: `interrupted`
const HARNESS: &str = r#"import * as m from "./main.mjs";
globalThis.hostWait = (ms) => new Promise((f) => setTimeout(() => f(), ms));
globalThis.hostNever = () => new Promise(() => {});
let over = false;
let sync = true;
let cancel;
const out = (s) => process.stdout.write(s + "\n");
const describe = (e) =>
  e?.name === "Interrupted"
    ? "interrupted"
    : e?.name === "Defect"
      ? "defect: " + e.message
      : "throw: " + String(e);
const show = (v) => {
  const f = v?.[Symbol.for("emela.fail")];
  return typeof f === "function" ? "error: " + f.call(v) : String(v);
};
const crash = (e) => {
  if (over) return;
  over = true;
  out(describe(e));
};
process.on("uncaughtException", crash);
process.on("beforeExit", () => {
  if (over) return;
  if (cancel !== undefined) {
    cancel();
    return;
  }
  over = true;
  out("interrupted");
});
try {
  const v = m.main();
  if (Object.prototype.toString.call(v) === "[object Generator]") {
    ({ stalled: cancel } = m.$start(v, (ok, r) => {
      if (over) return;
      over = true;
      out((sync ? "sync " : "async ") + (ok ? show(r) : describe(r)));
    }));
  } else {
    over = true;
    out(show(v));
  }
} catch (e) {
  crash(e);
}
sync = false;
"#;

/// A host function for the tests: resolves after `ms` milliseconds, and clears its timer when
/// `signal` aborts (spec 12.2). It prints `timer cleared` then.
const TIMER: &str = r#"export function sleep(ms, signal) {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, ms);
    signal?.addEventListener("abort", () => {
      clearTimeout(timer);
      process.stdout.write("timer cleared\n");
    }, { once: true });
  });
}
"#;

fn run(name: &str, m: Module) -> String {
    run_timed(name, m).0
}

/// Also returns how long node ran.
fn run_timed(name: &str, mut m: Module) -> (String, std::time::Duration) {
    tail::loopify(&mut m);
    assert_well_typed(&m);
    let scheduled = m.scheduler.is_some();
    if scheduled {
        m = scheduled::reached(&m);
    }
    let js = emit_module(
        &m,
        &Options {
            runtime: RuntimeMode::Import(None),
        },
    );
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("codegen-js-fiber")
        .join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.mjs"), &js).unwrap();
    std::fs::write(dir.join(RUNTIME_FILE), RUNTIME).unwrap();
    std::fs::write(dir.join("harness.mjs"), HARNESS).unwrap();
    std::fs::write(dir.join("timer.mjs"), TIMER).unwrap();
    let started = std::time::Instant::now();
    let out = Command::new("node")
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start node");
    let elapsed = started.elapsed();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.is_empty(), "node failed:\n{stderr}\n{js}");
    let shown = if scheduled { scheduled::own(&js) } else { js };
    insta::assert_snapshot!(name, shown);
    (String::from_utf8(out.stdout).unwrap(), elapsed)
}

/// Parts for building IR by hand.
struct Kit {
    /// An external function calling `console.log(x)`.
    log: FnId,
    /// `effect Res { fn name() -> String }`．
    res: EffectId,
    res_ty: TypeId,
    /// `effect Clock { suspend fn sleep(ms: Int) -> () }`．
    clock: EffectId,
    clock_ty: TypeId,
    /// A `JsClock` that waits for the Promise of `hostWait(ms)`, which the harness defines.
    js_clock: FnId,
    /// A `NeverClock` whose wait never ends.
    never_clock: FnId,
    /// `error Oops`．
    oops: CtorRef,
    /// `enum Exit[A, E] { Success(A), Failure(Cause[E]) }`．
    exit: EnumId,
    /// `enum CauseKind { Fail, Die }`．
    kind: EnumId,
    /// `@external type Cause[E]`．
    cause: EnumId,
    /// `@intrinsic type Task[A]`．
    fiber: EnumId,
    /// The functions of the scheduler that lowering calls for a group and its tasks.
    scope: FnId,
    fork: FnId,
    join: FnId,
    /// `Exit.attempt`, not suspending and suspending.
    attempt: [FnId; 2],
    /// The sets of a function that fails or not, and that suspends or not.
    errors: [TypeId; 2],
    effects: [TypeId; 2],
    /// The type of the run-time scope of a group.
    scope_ty: TypeId,
    /// Unused locals for an evidence table, the value of a group and the cause of its failure.
    evs: RefCell<Vec<Local>>,
    values: RefCell<Vec<Local>>,
    causes: RefCell<Vec<Local>>,
    /// `None` of the name of a public function of std.
    no_name: Expr,
    /// `fn() -> String`, the type of `name`'s implementation.
    name_ty: TypeId,
    /// The types of the bodies of run-time scopes, without and with `fails`. They return `any`: the tests
    /// build them without tracking the body's type.
    scope_body_ty: [TypeId; 2],
    /// The types of started tasks and attempted functions (`fn() -> any fails`), not suspending
    /// and suspending.
    thunk_ty: [TypeId; 2],
}

impl Kit {
    fn new(m: &mut Module) -> Kit {
        let log = external(m, "log", "console.log", vec![TypeId::STRING], TypeId::UNIT);
        let res = m.add_effect(EffectDef::new(
            "Res",
            vec![OpDef::new("name", vec![], TypeId::STRING)],
        ));
        let clock = m.add_effect(EffectDef::new(
            "Clock",
            vec![OpDef::suspend("sleep", vec![TypeId::INT], TypeId::UNIT)],
        ));
        let wait = external(m, "wait", "hostWait", vec![TypeId::INT], TypeId::UNIT);
        m.functions[wait].suspends = true;
        let js_clock = waiting_clock(m, clock, "JsClock", wait);
        let never = external(m, "never", "hostNever", vec![TypeId::INT], TypeId::UNIT);
        m.functions[never].suspends = true;
        let never_clock = waiting_clock(m, clock, "NeverClock", never);
        let oops = m.add_enum(EnumDef {
            name: "Oops".into(),
            params: 0,
            variants: vec![VariantDef::unit("Oops")],
            error: true,
            external: false,
        });
        let cause = scheduled::enum_id(m, "Std.Cause.Cause");
        let exit = scheduled::enum_id(m, "Std.Exit.Exit");
        let kind = scheduled::enum_id(m, "Std.Cause.CauseKind");
        // The type of a task is that of the scheduler, under its name in the language.
        let forked = scheduled::function(m, "fork", false);
        let Type::Enum(fiber, _) = *m.ty(m.functions[forked].ret) else {
            unreachable!("a task is a value of a type of Emela");
        };
        let scope_id = scheduled::enum_id(m, "Rootstock.Scheduler.Scope");
        let scope_ty = m.enum_type(scope_id, vec![]);
        let name_id = scheduled::enum_id(m, "Rootstock.Scheduler.Name");
        let name = m.enum_type(name_id, vec![]);
        let no_name = ctor_ty(m.none_ctor(), vec![name], vec![]);
        let cause_ty = m.enum_type(cause, vec![TypeId::UNIT]);
        let mut spare = |hint: &str, ty: TypeId| {
            let locals = (0..16).map(|_| m.local(hint, ty)).collect();
            RefCell::new(locals)
        };
        let evs = spare("ev", TypeId::EVIDENCE);
        let values = spare("v", TypeId::ANY);
        let causes = spare("c", cause_ty);
        Kit {
            evs,
            values,
            causes,
            log,
            res,
            res_ty: m.handler(res),
            clock,
            clock_ty: m.handler(clock),
            js_clock,
            never_clock,
            oops: CtorRef {
                enum_id: oops,
                variant: 0,
            },
            exit,
            kind,
            cause,
            fiber,
            scope: scheduled::function(m, "scope", true),
            fork: forked,
            join: scheduled::function(m, "join", true),
            attempt: [false, true].map(|suspends| scheduled::function(m, "attempt", suspends)),
            errors: [false, true].map(|fails| {
                m.intern(Type::Set(SetSummary {
                    fails,
                    ..SetSummary::default()
                }))
            }),
            effects: [false, true].map(|suspends| {
                m.intern(Type::Set(SetSummary {
                    suspends,
                    ev: true,
                    ..SetSummary::default()
                }))
            }),
            scope_ty,
            no_name,
            name_ty: m.fn_type(vec![], TypeId::STRING),
            scope_body_ty: [false, true].map(|fails| {
                m.func(FnType {
                    params: vec![scope_ty],
                    ret: TypeId::ANY,
                    fails,
                    suspends: true,
                    ev: true,
                    uses: false,
                    sets: None,
                })
            }),
            thunk_ty: [false, true].map(|suspends| {
                m.func(FnType {
                    params: vec![],
                    ret: TypeId::ANY,
                    fails: true,
                    suspends,
                    ev: true,
                    uses: false,
                    sets: None,
                })
            }),
        }
    }

    /// A Clock handler value.
    fn clock_ty(&self) -> TypeId {
        self.clock_ty
    }

    /// A Res handler value.
    fn res_ty(&self) -> TypeId {
        self.res_ty
    }

    /// `Fiber[a]`．
    fn fiber_ty(&self, a: TypeId) -> Type {
        Type::Enum(self.fiber, vec![a])
    }

    /// `Exit[a, E]`. The error set argument has no run-time representation (`()`).
    fn exit_ty(&self, a: TypeId) -> Type {
        Type::Enum(self.exit, vec![a, TypeId::UNIT])
    }

    /// `Cause[E]`．
    fn cause_ty(&self) -> Type {
        Type::Enum(self.cause, vec![TypeId::UNIT])
    }

    /// A Clock handler local.
    fn clock_local(&self, m: &mut Module, hint: &str) -> Local {
        m.local(hint, self.clock_ty())
    }

    /// A local for the run-time scope a `Fiber.scope` body receives.
    fn scope_local(&self, m: &mut Module, hint: &str) -> Local {
        m.local(hint, self.scope_ty)
    }

    /// `log(text)`．
    fn log(&self, text: &str) -> Expr {
        call(self.log, vec![string(text)])
    }

    /// `log(text); then`．
    fn log_then(&self, m: &mut Module, text: &str, then: Expr) -> Expr {
        self.then(m, self.log(text), then)
    }

    /// `first; then`, where `first` is `()`.
    fn then(&self, m: &mut Module, first: Expr, then: Expr) -> Expr {
        self.then_ty(m, first, Type::Unit, then)
    }

    /// `first; then`, where `first` is of type `ty`.
    fn then_ty(&self, m: &mut Module, first: Expr, ty: Type, then: Expr) -> Expr {
        let x = m.local("_", ty);
        let_(x, first, then)
    }

    /// `h.sleep(ms)` with the clock in `c`.
    fn sleep(&self, c: Local, ms: i32) -> Expr {
        call_op(var(c), self.clock, 0, vec![int(ms)], false, true)
    }

    /// `with c = JsClock, n = NeverClock { body }`．
    fn clocks(&self, c: Local, n: Local, body: Expr) -> Expr {
        with(
            vec![
                WithBind::new(c, call(self.js_clock, vec![])),
                WithBind::new(n, call(self.never_clock, vec![])),
            ],
            body,
        )
    }

    /// The value of `handler Name: Res { fn name() { "name" } }`.
    fn handler(&self, name: &str) -> Expr {
        Expr::Handler {
            name: name.into(),
            effect: self.res,
            ops: vec![lambda(vec![], self.name_ty, string(name))],
        }
    }

    /// `with` a handler that prints `init <name>` on init and `release <name>` on release.
    fn managed(&self, m: &mut Module, name: &str, body: Expr) -> Expr {
        let h = m.local("h", self.res_ty());
        let init = self.log_then(m, &format!("init {name}"), self.handler(name));
        let bind = WithBind::managed(h, init, name, self.log(&format!("release {name}")));
        with(vec![bind], body)
    }

    /// `with` a handler whose release prints `release <name>` and then calls `panic(message)`.
    fn breaking(&self, m: &mut Module, name: &str, message: &str, body: Expr) -> Expr {
        let h = m.local("h", self.res_ty());
        let release = self.log_then(
            m,
            &format!("release {name}"),
            builtin(Builtin::Panic, vec![string(message)]),
        );
        with(
            vec![WithBind::managed(h, self.handler(name), name, release)],
            body,
        )
    }

    fn oops(&self) -> Expr {
        fail(ctor(self.oops, vec![]))
    }

    /// `with s = Tasks() { body }`: the run-time scope of a group.
    fn scope(&self, s: Local, fails: bool, body: Expr) -> Expr {
        self.group(false, s, fails, body)
    }

    /// The run-time scope of a background (`Task.Background`).
    fn background(&self, s: Local, fails: bool, body: Expr) -> Expr {
        self.group(true, s, fails, body)
    }

    /// `Scheduler.scope(background, None, |s| body)`, whose failure is raised here.
    fn group(&self, background: bool, s: Local, fails: bool, body: Expr) -> Expr {
        let ev = self.spare(&self.evs);
        let ty = self.scope_body_ty[usize::from(fails)];
        let body = suspend_lambda(vec![s, ev], ty, body);
        let exit = self.call(
            self.scope,
            vec![TypeId::ANY, self.errors[usize::from(fails)]],
            vec![bool(background), self.no_name.clone(), body],
            true,
        );
        let (v, c) = (self.spare(&self.values), self.spare(&self.causes));
        match_(
            exit,
            vec![
                arm(p_ctor(self.exit(EXIT_SUCCESS), vec![Pat::Bind(v)]), var(v)),
                arm(
                    p_ctor(self.exit(EXIT_FAILURE), vec![Pat::Bind(c)]),
                    fiber(FiberOp::CauseRaise { fails }, vec![var(c)]),
                ),
            ],
        )
    }

    fn call(&self, f: FnId, ty_args: Vec<TypeId>, args: Vec<Expr>, suspends: bool) -> Expr {
        Expr::Call {
            callee: Callee::Direct { f, ty_args },
            args,
            fails: false,
            suspends,
        }
    }

    fn spare(&self, locals: &RefCell<Vec<Local>>) -> Local {
        locals.borrow_mut().pop().expect("enough locals")
    }

    fn exit(&self, variant: usize) -> CtorRef {
        CtorRef {
            enum_id: self.exit,
            variant,
        }
    }

    /// `s.start(|| body)`．
    fn fork(&self, s: Local, body: Expr) -> Expr {
        self.fork_as(s, true, body)
    }

    /// `s.start(|| body)`, for a `body` that suspends or not.
    fn fork_as(&self, s: Local, suspends: bool, body: Expr) -> Expr {
        let run = self.thunk(suspends, body);
        let ty_args = vec![TypeId::ANY, self.errors[1]];
        self.call(self.fork, ty_args, vec![var(s), run], false)
    }

    /// `|| body`．
    fn thunk(&self, suspends: bool, body: Expr) -> Expr {
        let ev = self.spare(&self.evs);
        let ty = self.thunk_ty[usize::from(suspends)];
        if suspends {
            suspend_lambda(vec![ev], ty, body)
        } else {
            lambda(vec![ev], ty, body)
        }
    }

    /// `task.join()`．
    fn join(&self, task: Local) -> Expr {
        self.call(self.join, vec![TypeId::ANY], vec![var(task)], true)
    }

    /// `Exit.attempt(|| body)`．
    fn attempt(&self, suspends: bool, body: Expr) -> Expr {
        let run = self.thunk(suspends, body);
        let k = usize::from(suspends);
        let ty_args = vec![TypeId::ANY, self.errors[1], self.effects[k]];
        self.call(self.attempt[k], ty_args, vec![run, unit()], suspends)
    }

    /// Describes an Exit: `Success <value>` (an Int) or `<kind> <Cause.to_string>`.
    fn describe(&self, m: &mut Module, exit: Expr) -> Expr {
        // Some tests describe the Exit of a `()` fiber that never succeeds, so the value is `any`.
        let (v, c) = (m.local("v", TypeId::ANY), m.local("c", self.cause_ty()));
        let kind = |k: usize| CtorRef {
            enum_id: self.kind,
            variant: k,
        };
        let kind_name = match_(
            fiber(FiberOp::CauseKind { kind: self.kind }, vec![var(c)]),
            vec![
                arm(p_ctor(kind(CAUSE_FAIL), vec![]), string("Fail")),
                arm(p_ctor(kind(CAUSE_DIE), vec![]), string("Die")),
            ],
        );
        let exit_ctor = |k: usize| CtorRef {
            enum_id: self.exit,
            variant: k,
        };
        match_(
            exit,
            vec![
                arm(
                    p_ctor(exit_ctor(EXIT_SUCCESS), vec![Pat::Bind(v)]),
                    Expr::Concat(vec![lit_part("Success "), value_part(var(v), TypeId::INT)]),
                ),
                arm(
                    p_ctor(exit_ctor(EXIT_FAILURE), vec![Pat::Bind(c)]),
                    Expr::Concat(vec![
                        value_part(kind_name, TypeId::STRING),
                        lit_part(" "),
                        value_part(fiber(FiberOp::CauseToString, vec![var(c)]), TypeId::STRING),
                    ]),
                ),
            ],
        )
    }

    /// `log(describe(exit))`．
    fn log_exit(&self, m: &mut Module, exit: Expr) -> Expr {
        let d = self.describe(m, exit);
        call(self.log, vec![d])
    }
}

/// An external function calling the host function `path` (a global reference).
fn external(m: &mut Module, name: &str, path: &str, params: Vec<TypeId>, ret: TypeId) -> FnId {
    let f = m.declare(name, false);
    let ps = params.into_iter().map(|t| m.local("x", t)).collect();
    m.define_external(
        f,
        ps,
        ret,
        External {
            bindings: vec![ExternalBinding {
                target: "js".into(),
                host: HostRef::Global(path.into()),
            }],
            pure: false,
        },
    );
    f
}

/// A function type that neither fails nor takes an evidence table.
fn fn_ty(params: Vec<TypeId>, ret: TypeId, suspends: bool) -> Type {
    Type::Fn(FnType {
        params,
        ret,
        fails: false,
        suspends,
        ev: false,
        uses: false,
        sets: None,
    })
}

/// The type of an implementation of Clock's `sleep`: `fn(Int) -> ()`.
fn sleep_ty(m: &mut Module, suspends: bool) -> TypeId {
    m.intern(fn_ty(vec![TypeId::INT], TypeId::UNIT, suspends))
}

fn with(binds: Vec<WithBind>, body: Expr) -> Expr {
    Expr::With {
        binds,
        body: Box::new(body),
    }
}

fn main_fn(m: &mut Module, suspends: bool, ret: TypeId, body: Expr) {
    let main = m.declare("main", true);
    m.functions[main].suspends = suspends;
    m.define(main, vec![], ret, body);
}

/// Statements in order: `a; b; …; last`, where all but `last` are `()`.
fn seq(k: &Kit, m: &mut Module, es: Vec<Expr>) -> Expr {
    seq_ty(k, m, es.into_iter().map(|e| (e, Type::Unit)).collect())
}

/// Like `seq`, with the type of each statement's discarded value (the last type is unused).
fn seq_ty(k: &Kit, m: &mut Module, mut es: Vec<(Expr, Type)>) -> Expr {
    let mut body = es.pop().unwrap().0;
    while let Some((e, ty)) = es.pop() {
        body = k.then_ty(m, e, ty, body);
    }
    body
}

fn add(a: Expr, b: Expr) -> Expr {
    bin(BinOp::Add, OpTy::Int, a, b)
}

#[test]
fn children_run_concurrently_and_are_joined() {
    // The scope waits only where the fibers wait: b's much shorter sleep ends first (11.1, 11.2).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
    );
    let (a, b) = (
        m.local("a", k.fiber_ty(TypeId::INT)),
        m.local("b", k.fiber_ty(TypeId::INT)),
    );
    let (x, y) = (m.local("x", TypeId::INT), m.local("y", TypeId::INT));
    let child_a = seq(&k, &mut m, vec![k.sleep(c, 300), k.log("a"), int(1)]);
    let child_b = seq(&k, &mut m, vec![k.sleep(c, 10), k.log("b"), int(2)]);
    let joined = k.log_then(&mut m, "joined", add(var(x), var(y)));
    let body = let_(
        a,
        k.fork(s, child_a),
        let_(
            b,
            k.fork(s, child_b),
            let_(x, k.join(a), let_(y, k.join(b), joined)),
        ),
    );
    main_fn(
        &mut m,
        true,
        TypeId::INT,
        k.clocks(c, n, k.scope(s, false, body)),
    );
    assert_eq!(run("join", m), "b\na\njoined\nasync 3\n");
}

#[test]
fn the_body_value_interrupts_the_remaining_children() {
    // When the body returns, the children still running are interrupted, and the scope returns
    // after their releases (11.2, 11.4).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
    );
    let stuck = k.managed(&mut m, "A", k.sleep(n, 1));
    let quick = k.log("quick");
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, stuck), k.fiber_ty(TypeId::UNIT)),
            (k.fork(s, quick), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(c, 10), Type::Unit),
            (k.log("body done"), Type::Unit),
            (int(7), Type::Int),
        ],
    );
    let r = m.local("r", TypeId::INT);
    let main = let_(
        r,
        k.scope(s, false, body),
        k.log_then(&mut m, "after", var(r)),
    );
    main_fn(&mut m, true, TypeId::INT, k.clocks(c, n, main));
    assert_eq!(
        run("body_value", m),
        "init A\nquick\nbody done\nrelease A\nafter\nasync 7\n"
    );
}

#[test]
fn a_failing_child_interrupts_its_siblings_and_the_body() {
    // A child's error interrupts the siblings and the body, and becomes the scope's error (11.2).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
    );
    let failing = seq(&k, &mut m, vec![k.sleep(c, 10), k.oops()]);
    let stuck = k.managed(&mut m, "A", k.sleep(n, 1));
    let inner = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, failing), k.fiber_ty(TypeId::NEVER)),
            (k.fork(s, stuck), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(n, 1), Type::Unit),
            (int(1), Type::Int),
        ],
    );
    let body = k.managed(&mut m, "B", inner);
    main_fn(
        &mut m,
        true,
        TypeId::INT,
        k.clocks(c, n, k.scope(s, true, body)),
    );
    assert_eq!(
        run("child_fails", m),
        "init B\ninit A\nrelease A\nrelease B\nasync error: Oops\n"
    );
}

#[test]
fn later_failures_are_added_as_notes() {
    // The first failure is the result; a sibling failing while it unwinds is a note (11.2).
    for (name, first, expected) in [
        (
            "notes_defect",
            false,
            "release B\nasync defect: first\nnote: another task also failed: defect: second\n",
        ),
        (
            "notes_error",
            true,
            "release B\nasync error: Oops\nnote: another task also failed: defect: second\n",
        ),
    ] {
        let mut m = scheduled::module();
        let k = Kit::new(&mut m);
        let (c, n, s) = (
            k.clock_local(&mut m, "c"),
            k.clock_local(&mut m, "n"),
            k.scope_local(&mut m, "s"),
        );
        let failure = if first {
            k.oops()
        } else {
            builtin(Builtin::Panic, vec![string("first")])
        };
        let failing = seq(&k, &mut m, vec![k.sleep(c, 10), failure]);
        let breaking = k.breaking(&mut m, "B", "second", k.sleep(n, 1));
        let body = seq_ty(
            &k,
            &mut m,
            vec![
                (k.fork(s, failing), k.fiber_ty(TypeId::NEVER)),
                (k.fork(s, breaking), k.fiber_ty(TypeId::UNIT)),
                (k.sleep(n, 1), Type::Unit),
                (int(1), Type::Int),
            ],
        );
        main_fn(
            &mut m,
            true,
            TypeId::INT,
            k.clocks(c, n, k.scope(s, true, body)),
        );
        assert_eq!(run(name, m), expected);
    }
}

#[test]
fn a_background_waits_for_its_tasks_without_interrupting_them() {
    // The release of a background waits until its tasks end, and does not interrupt them
    // (`[task.background]`).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
    );
    let ends = seq(
        &k,
        &mut m,
        vec![k.sleep(c, 300), k.log("task ends"), unit()],
    );
    let task = k.managed(&mut m, "A", ends);
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, task), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(c, 1), Type::Unit),
            (k.log("body ends"), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    main_fn(
        &mut m,
        true,
        TypeId::INT,
        k.clocks(c, n, k.background(s, false, body)),
    );
    assert_eq!(
        run("background", m),
        "init A\nbody ends\ntask ends\nrelease A\nasync 0\n"
    );
}

#[test]
fn attempt_turns_failures_into_values() {
    // attempt is the boundary that turns Fail and Die into values; raise throws them again
    // (11.5).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let fails = k.attempt(false, k.oops());
    let dies = k.attempt(false, builtin(Builtin::Panic, vec![string("boom")]));
    let ok = k.attempt(false, int(5));
    let (e, cause) = (
        m.local("e", k.exit_ty(TypeId::NEVER)),
        m.local("cause", k.cause_ty()),
    );
    let raised = escape(
        fiber(FiberOp::CauseRaise { fails: true }, vec![var(cause)]),
        vec![arm(p_ctor(k.oops, vec![]), k.log("caught Oops"))],
    );
    let failure = CtorRef {
        enum_id: k.exit,
        variant: EXIT_FAILURE,
    };
    let reraise = let_(
        e,
        k.attempt(false, k.oops()),
        match_(
            var(e),
            vec![
                arm(p_ctor(failure, vec![Pat::Bind(cause)]), raised),
                arm(Pat::Wild, unit()),
            ],
        ),
    );
    let lines = vec![
        k.log_exit(&mut m, fails),
        k.log_exit(&mut m, dies),
        k.log_exit(&mut m, ok),
        reraise,
        int(0),
    ];
    let body = seq(&k, &mut m, lines);
    main_fn(&mut m, false, TypeId::INT, body);
    assert_eq!(
        run("attempt", m),
        "Fail error: Oops\nDie defect: boom\nSuccess 5\ncaught Oops\n0\n"
    );
}

#[test]
fn attempt_does_not_catch_its_own_interruption() {
    // A child inside attempt is still interrupted when the scope ends (11.5).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
    );
    let attempted = k.attempt(true, k.sleep(n, 1));
    let child = seq_ty(
        &k,
        &mut m,
        vec![
            (attempted, k.exit_ty(TypeId::UNIT)),
            (k.log("attempt returned"), Type::Unit),
            (unit(), Type::Unit),
        ],
    );
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, child), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(c, 1), Type::Unit),
            (k.log("body done"), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    main_fn(
        &mut m,
        true,
        TypeId::INT,
        k.clocks(c, n, k.scope(s, false, body)),
    );
    assert_eq!(run("attempt_interrupt", m), "body done\nasync 0\n");
}

/// `Scheduler.wait_for(waiter, owner, "take", || log("left"))`.
fn kernel_wait(k: &Kit, m: &mut Module, waiter: Local) -> Expr {
    let make = scheduled::function(m, "owner", false);
    let owner = call(make, vec![string("line"), bool(false)]);
    let Type::Fn(leave_ty) = fn_ty(vec![], TypeId::UNIT, false) else {
        unreachable!("a function type");
    };
    let leave_ty = m.func(FnType {
        ev: true,
        ..leave_ty
    });
    let leave = lambda(
        vec![m.local("ev", TypeId::EVIDENCE)],
        leave_ty,
        k.log("left"),
    );
    let wait = scheduled::function(m, "wait_for", true);
    call_suspends(wait, vec![var(waiter), owner, string("take"), leave])
}

/// A local for a waiter, and `Scheduler.waiter()`.
fn waiter(m: &mut Module) -> (Local, Expr) {
    let make = scheduled::function(m, "waiter", false);
    let ty = m.functions[make].ret;
    (m.local("w", ty), call(make, vec![]))
}

#[test]
fn a_woken_wait_goes_on() {
    // `leave` is only for a wait that is given up.
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
    );
    let (w, made) = waiter(&mut m);
    let wakes = vec![
        k.sleep(c, 10),
        k.log("wakes"),
        call(scheduled::function(&m, "serve", false), vec![var(w)]),
        k.log("still runs"),
        unit(),
    ];
    let wakes = seq(&k, &mut m, wakes);
    let waits = kernel_wait(&k, &mut m, w);
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, wakes), k.fiber_ty(TypeId::UNIT)),
            (k.log("waits"), Type::Unit),
            (waits, Type::Unit),
            (k.log("goes on"), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    let body = let_(w, made, k.scope(s, false, body));
    main_fn(&mut m, true, TypeId::INT, k.clocks(c, n, body));
    assert_eq!(
        run("kernel_wake", m),
        "waits\nwakes\nstill runs\ngoes on\nasync 0\n"
    );
}

#[test]
fn a_wait_given_up_leaves_once() {
    // The scope ends while a child waits: the interruption calls `leave`, and the child unwinds.
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
    );
    let (w, made) = waiter(&mut m);
    let waits = vec![kernel_wait(&k, &mut m, w), k.log("goes on"), unit()];
    let waits = seq(&k, &mut m, waits);
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, waits), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(c, 10), Type::Unit),
            (k.log("body done"), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    let body = let_(w, made, k.scope(s, false, body));
    main_fn(&mut m, true, TypeId::INT, k.clocks(c, n, body));
    assert_eq!(run("kernel_leave", m), "body done\nleft\nasync 0\n");
}

#[test]
fn starting_on_a_closed_group_is_a_defect() {
    // A start on a group whose body has ended is a defect (`[task.group]`). The types keep the
    // capability inside its with; the IR built by hand lets it out.
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let s1 = k.scope_local(&mut m, "s");
    let x = k.scope_local(&mut m, "x");
    let start_after = let_(x, k.scope(s1, false, var(s1)), k.fork(x, int(1)));
    let lines = vec![k.log_exit(&mut m, k.attempt(true, start_after)), int(0)];
    let body = seq(&k, &mut m, lines);
    main_fn(&mut m, true, TypeId::INT, body);
    assert_eq!(
        run("after_close", m),
        "Die defect: tasks were used after they closed\nsync 0\n"
    );
}

#[test]
fn an_exhausted_call_in_a_child_fails_the_child() {
    // A wait inside a non-suspending function that nothing can end is a defect of the
    // child, which closes the scope as any other defect does.
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s, h) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
        m.local("h", k.fiber_ty(TypeId::UNIT)),
    );
    let inner = m.declare("inner", false);
    let n2 = k.clock_local(&mut m, "n");
    let waits = scheduled::in_place(&mut m, TypeId::UNIT, k.sleep(n2, 1));
    let inner_body = with(vec![WithBind::new(n2, call(k.never_clock, vec![]))], waits);
    m.define(inner, vec![], TypeId::UNIT, inner_body);
    let child = k.fork_as(s, false, call(inner, vec![]));
    let body = let_(
        h,
        child,
        seq(
            &k,
            &mut m,
            vec![k.sleep(c, 1), k.log("body goes on"), int(0)],
        ),
    );
    main_fn(
        &mut m,
        true,
        TypeId::INT,
        k.clocks(c, n, k.scope(s, false, body)),
    );
    assert_eq!(
        run("sync_child", m),
        "sync defect: deadlock\nnote: a task waits for `never`\n"
    );
}

#[test]
fn a_running_release_is_not_interrupted() {
    // The scope ends while a child runs a suspending release; the interruption waits for it
    // (11.4).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s, a) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
        m.local("a", k.res_ty()),
    );
    let release = seq(
        &k,
        &mut m,
        vec![k.log("release A"), k.sleep(c, 20), k.log("released A")],
    );
    let child_body = seq(&k, &mut m, vec![k.log("child done"), unit()]);
    let child = with(
        vec![WithBind::managed(a, k.handler("A"), "A", release)],
        child_body,
    );
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, child), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(c, 10), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    let r = m.local("r", TypeId::INT);
    let main = let_(
        r,
        k.scope(s, false, body),
        k.log_then(&mut m, "after scope", var(r)),
    );
    main_fn(&mut m, true, TypeId::INT, k.clocks(c, n, main));
    assert_eq!(
        run("release_hold", m),
        "child done\nrelease A\nreleased A\nafter scope\nasync 0\n"
    );
}

#[test]
fn an_inner_scope_failure_only_unwinds_its_body() {
    // A child failure interrupts the body of its own scope, not the outer one (11.2).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s, s2, o) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
        k.scope_local(&mut m, "s2"),
        m.local("o", k.fiber_ty(TypeId::UNIT)),
    );
    let outer_child_body = seq(
        &k,
        &mut m,
        vec![k.sleep(c, 300), k.log("outer child done"), unit()],
    );
    let outer_child = k.managed(&mut m, "O", outer_child_body);
    let failing = seq(&k, &mut m, vec![k.sleep(c, 5), k.oops()]);
    let inner_body = k.managed(&mut m, "I", k.sleep(n, 1));
    let inner = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s2, failing), k.fiber_ty(TypeId::NEVER)),
            (inner_body, Type::Unit),
        ],
    );
    let attempted = k.attempt(true, k.scope(s2, true, inner));
    let logged = k.log_exit(&mut m, attempted);
    let rest = seq(&k, &mut m, vec![logged, k.join(o), string("end")]);
    let body = let_(o, k.fork(s, outer_child), rest);
    main_fn(
        &mut m,
        true,
        TypeId::STRING,
        k.clocks(c, n, k.scope(s, false, body)),
    );
    assert_eq!(
        run("nested", m),
        "init I\ninit O\nrelease I\nFail error: Oops\nouter child done\nrelease O\nasync end\n"
    );
}

#[test]
fn a_dropped_main_unwinds_its_children() {
    // When the host completes nothing more, the fiber that waits for it gets a defect, which closes
    // the others.
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s, h) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
        m.local("h", k.fiber_ty(TypeId::UNIT)),
    );
    let stuck = k.managed(&mut m, "A", k.sleep(n, 1));
    let body = let_(h, k.fork(s, stuck), k.join(h));
    let main = k.managed(&mut m, "M", k.scope(s, false, body));
    main_fn(&mut m, true, TypeId::UNIT, k.clocks(c, n, main));
    assert_eq!(
        run("dropped_main", m),
        "init M\ninit A\nrelease A\nrelease M\n\
         async defect: the host will not complete `never`\n\
         note: the body waits in `join`\nnote: a task waits for `never`\n"
    );
}

#[test]
fn fiber_operations_are_dumped() {
    let mut m = Module::new();
    let exit = m.add_enum(EnumDef {
        name: "Exit".into(),
        params: 2,
        variants: vec![],
        error: false,
        external: true,
    });
    let of = |m: &mut Module, ret| {
        m.func(FnType {
            params: vec![],
            ret,
            fails: false,
            suspends: true,
            ev: false,
            uses: false,
            sets: None,
        })
    };
    let kernel = |op, args| fiber(FiberOp::Kernel(op), args);
    let (code, r) = (
        m.local("code", TypeId::ANY),
        m.local("r", Type::Enum(exit, vec![TypeId::INT, TypeId::UNIT])),
    );
    let run_ty = of(&mut m, TypeId::UNIT);
    let run = suspend_lambda(vec![], run_ty, kernel(KernelOp::Stop, vec![]));
    let value_ty = of(&mut m, TypeId::INT);
    let capture = KernelOp::Capture {
        exit,
        suspends: true,
    };
    let captured = kernel(capture, vec![suspend_lambda(vec![], value_ty, int(1))]);
    let u = m.local("_", TypeId::UNIT);
    let body = let_(
        code,
        kernel(KernelOp::Code, vec![run]),
        let_(
            u,
            kernel(KernelOp::RunCode, vec![var(code)]),
            let_(r, captured, int(1)),
        ),
    );
    main_fn(&mut m, true, TypeId::INT, body);
    let text = dump(&m);
    let main = &text[text.find("export suspend fn main").unwrap()..];
    insta::assert_snapshot!("dump", main);
}

#[test]
fn a_fiber_that_catches_a_failure_while_unwinding_is_unwound_again() {
    // The child C is interrupted while it waits in an inner scope, whose child runs its release
    // by then. The inner child fails after its release, so the inner scope returns that error and
    // C's escape catches it. C is still interrupted: it unwinds again at its next suspension point
    // (11.4).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let (c, n, s, s2, r) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
        k.scope_local(&mut m, "s2"),
        m.local("r", k.res_ty()),
    );
    let release = seq(
        &k,
        &mut m,
        vec![k.log("release R"), k.sleep(c, 20), k.log("released R")],
    );
    let held = with(
        vec![WithBind::managed(r, k.handler("R"), "R", release)],
        unit(),
    );
    let inner_child = seq(&k, &mut m, vec![held, k.oops()]);
    let inner = k.scope(
        s2,
        true,
        seq_ty(
            &k,
            &mut m,
            vec![
                (k.fork(s2, inner_child), k.fiber_ty(TypeId::NEVER)),
                (k.sleep(n, 1), Type::Unit),
                (unit(), Type::Unit),
            ],
        ),
    );
    let caught = escape(inner, vec![arm(p_ctor(k.oops, vec![]), k.log("caught"))]);
    let child = seq(
        &k,
        &mut m,
        vec![
            caught,
            k.log("after escape"),
            k.sleep(c, 1),
            k.log("not reached"),
            unit(),
        ],
    );
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, child), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(c, 10), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    main_fn(
        &mut m,
        true,
        TypeId::INT,
        k.clocks(c, n, k.scope(s, false, body)),
    );
    assert_eq!(
        run("unwound_again", m),
        "release R\nreleased R\ncaught\nafter escape\nasync 0\n"
    );
}

/// An external function `name` exported by the module `module` (next to main.mjs). With
/// `suspends`, it is an `@external suspend fn`.
fn module_external(
    m: &mut Module,
    name: &str,
    module: &str,
    export: &str,
    params: Vec<TypeId>,
    suspends: bool,
) -> FnId {
    let f = m.declare(name, false);
    let ps = params.into_iter().map(|t| m.local("x", t)).collect();
    m.define_external(
        f,
        ps,
        TypeId::UNIT,
        External {
            bindings: vec![ExternalBinding {
                target: "js".into(),
                host: HostRef::Import {
                    module: HostModule::File(module.into()),
                    name: export.into(),
                },
            }],
            pure: false,
        },
    );
    m.functions[f].suspends = suspends;
    f
}

/// `handler name: Clock { fn sleep(ms) { wait(ms) } }` of a suspending external function `wait`.
fn waiting_clock(m: &mut Module, clock: EffectId, name: &str, wait: FnId) -> FnId {
    let f = m.declare(name, false);
    let ms = m.local("ms", TypeId::INT);
    let op_ty = sleep_ty(m, true);
    m.define(
        f,
        vec![],
        m.handler_type(clock),
        Expr::Handler {
            name: name.into(),
            effect: clock,
            ops: vec![suspend_lambda(
                vec![ms],
                op_ty,
                call_suspends(wait, vec![var(ms)]),
            )],
        },
    );
    f
}

#[test]
fn a_busy_fiber_keeps_the_thread() {
    // A fiber running a long suspending loop that never really suspends (its clock returns at
    // once) runs until it ends: nothing makes it yield to the heartbeat fiber (`[task.basic]`).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let instant = m.declare("InstantClock", false);
    let ms = m.local("ms", TypeId::INT);
    let op_ty = sleep_ty(&mut m, false);
    m.define(
        instant,
        vec![],
        k.clock_ty(),
        Expr::Handler {
            name: "InstantClock".into(),
            effect: k.clock,
            ops: vec![lambda(vec![ms], op_ty, unit())],
        },
    );
    // suspend fn spin(h, n) = if n == 0 { () } else { h.sleep(0); spin(h, n - 1) }
    let spin = m.declare("spin", false);
    m.functions[spin].suspends = true;
    let (h, n) = (k.clock_local(&mut m, "h"), m.local("n", TypeId::INT));
    let again = k.then(
        &mut m,
        k.sleep(h, 0),
        call_suspends(
            spin,
            vec![var(h), bin(BinOp::Sub, OpTy::Int, var(n), int(1))],
        ),
    );
    m.define(
        spin,
        vec![h, n],
        TypeId::UNIT,
        if_(bin(BinOp::Eq, OpTy::Int, var(n), int(0)), unit(), again),
    );
    // suspend fn beat(c, n) = if n == 0 { () } else { c.sleep(1); log("beat"); beat(c, n - 1) }
    let beat = m.declare("beat", false);
    m.functions[beat].suspends = true;
    let (c2, n2) = (k.clock_local(&mut m, "c"), m.local("n", TypeId::INT));
    let next = seq(
        &k,
        &mut m,
        vec![
            k.sleep(c2, 1),
            k.log("beat"),
            call_suspends(
                beat,
                vec![var(c2), bin(BinOp::Sub, OpTy::Int, var(n2), int(1))],
            ),
        ],
    );
    m.define(
        beat,
        vec![c2, n2],
        TypeId::UNIT,
        if_(bin(BinOp::Eq, OpTy::Int, var(n2), int(0)), unit(), next),
    );
    let (c, n, s, i, b) = (
        k.clock_local(&mut m, "c"),
        k.clock_local(&mut m, "n"),
        k.scope_local(&mut m, "s"),
        k.clock_local(&mut m, "i"),
        m.local("b", k.fiber_ty(TypeId::UNIT)),
    );
    let busy = with(
        vec![WithBind::new(i, call(instant, vec![]))],
        seq(
            &k,
            &mut m,
            vec![
                call_suspends(spin, vec![var(i), int(2_000_000)]),
                k.log("busy done"),
                unit(),
            ],
        ),
    );
    let body = let_(
        b,
        k.fork(s, busy),
        seq_ty(
            &k,
            &mut m,
            vec![
                (
                    k.fork(s, call_suspends(beat, vec![var(c), int(3)])),
                    k.fiber_ty(TypeId::UNIT),
                ),
                (k.join(b), Type::Unit),
                (int(0), Type::Int),
            ],
        ),
    );
    main_fn(
        &mut m,
        true,
        TypeId::INT,
        k.clocks(c, n, k.scope(s, false, body)),
    );
    assert_eq!(run("busy", m), "busy done\nsync 0\n");
}

#[test]
fn interrupting_a_sleeper_clears_its_timer() {
    // A child sleeps 10 s in a handler that waits for a host timer. When the scope ends, the
    // child is interrupted, the AbortSignal passed to the host function aborts, and node exits at
    // once (12.2).
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let wait = module_external(
        &mut m,
        "timer_sleep",
        "./timer.mjs",
        "sleep",
        vec![TypeId::INT],
        true,
    );
    let host_clock = waiting_clock(&mut m, k.clock, "HostClock", wait);
    let (c, s) = (k.clock_local(&mut m, "c"), k.scope_local(&mut m, "s"));
    let sleeper = k.managed(&mut m, "A", k.sleep(c, 10_000));
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (k.fork(s, sleeper), k.fiber_ty(TypeId::UNIT)),
            (k.sleep(c, 1), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    let main = with(
        vec![WithBind::new(c, call(host_clock, vec![]))],
        k.scope(s, false, body),
    );
    main_fn(&mut m, true, TypeId::INT, main);
    let (out, elapsed) = run_timed("abort", m);
    assert_eq!(out, "init A\ntimer cleared\nrelease A\nasync 0\n");
    assert!(elapsed.as_secs() < 5, "node ran for {elapsed:?}");
}

#[test]
fn stalled_sleepers_wake_in_time_order() {
    // The form of TestClock (8.8): each sleeper waits until the run stalls, and the earliest time
    // wakes first; equal times wake in the order of the calls. An interrupted sleeper is taken
    // back. Here `sleep(ms)` waits for the time `ms` itself. No sleeper waits for the host
    // (`[effect.state]`), so main ends before `$start` returns.
    let mut m = scheduled::module();
    let k = Kit::new(&mut m);
    let stalled = m.declare("when_stalled", false);
    let at = m.local("at", TypeId::INT);
    let wait = scheduled::function(&m, "sleep_until", true);
    let at_ms = builtin(Builtin::Int64FromInt, vec![var(at)]);
    m.functions[stalled].suspends = true;
    m.define(
        stalled,
        vec![at],
        TypeId::UNIT,
        call_suspends(wait, vec![at_ms]),
    );
    let virtual_clock = waiting_clock(&mut m, k.clock, "VirtualClock", stalled);
    let (c, s, inner) = (
        k.clock_local(&mut m, "c"),
        k.scope_local(&mut m, "s"),
        k.scope_local(&mut m, "inner"),
    );
    let sleeper = |k: &Kit, m: &mut Module, s: Local, at: i32, text: &str| {
        let body = seq(k, m, vec![k.sleep(c, at), k.log(text), unit()]);
        k.fork(s, body)
    };
    let a = sleeper(&k, &mut m, s, 30, "A at 30");
    let b = sleeper(&k, &mut m, s, 10, "B at 10");
    let cc = sleeper(&k, &mut m, s, 10, "C at 10");
    let dropped = sleeper(&k, &mut m, inner, 5, "D at 5");
    let sleeper_ty = k.fiber_ty(TypeId::UNIT);
    // D is started in a group of its own, which ends (interrupting D) before D wakes.
    let stopped = seq_ty(
        &k,
        &mut m,
        vec![
            (dropped, sleeper_ty.clone()),
            (k.sleep(c, 1), Type::Unit),
            (unit(), Type::Unit),
        ],
    );
    let body = seq_ty(
        &k,
        &mut m,
        vec![
            (a, sleeper_ty.clone()),
            (b, sleeper_ty.clone()),
            (cc, sleeper_ty),
            (k.scope(inner, false, stopped), Type::Any),
            (k.sleep(c, 40), Type::Unit),
            (k.log("body at 40"), Type::Unit),
            (int(0), Type::Int),
        ],
    );
    let main = with(
        vec![WithBind::new(c, call(virtual_clock, vec![]))],
        k.scope(s, false, body),
    );
    main_fn(&mut m, true, TypeId::INT, main);
    assert_eq!(
        run("stalled", m),
        "B at 10\nC at 10\nA at 30\nbody at 40\nsync 0\n"
    );
}
