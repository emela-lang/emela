//! Suspension and resumption (spec 8.4, 14.5, 16.5). Builds IR by hand, emits JS and runs it on
//! node. Suspending functions become generators stepped by the runtime's `$start`. The emitted JS
//! is also snapshotted with insta.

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
/// entry module (emela-driver), it also prints whether it finished before `$start` returned
/// (`sync` / `async`).
///
/// - a value: `sync 42`; an error: `async error: Oops`; a defect: `sync defect: …`
/// - the event loop emptied while it waits, or a call that waits in a non-suspending function: the
///   defect of an exhaustion
/// - a defect inside a host callback: `defect: …`
const HARNESS: &str = r#"import * as m from "./main.mjs";
globalThis.hostNever = () => new Promise(() => {});
let over = false;
let sync = true;
let stalled;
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
  stalled();
});
try {
  const v = m.main();
  if (Object.prototype.toString.call(v) === "[object Generator]") {
    ({ stalled } = m.$start(v, (ok, r) => {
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

fn run(name: &str, mut m: Module) -> String {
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
        .join("codegen-js-suspend")
        .join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.mjs"), &js).unwrap();
    std::fs::write(dir.join(RUNTIME_FILE), RUNTIME).unwrap();
    std::fs::write(dir.join("harness.mjs"), HARNESS).unwrap();
    let out = Command::new("node")
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start node");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.is_empty(), "node failed:\n{stderr}\n{js}");
    let shown = if scheduled { scheduled::own(&js) } else { js };
    insta::assert_snapshot!(name, shown);
    String::from_utf8(out.stdout).unwrap()
}

fn int_op(op: BinOp, a: Expr, b: Expr) -> Expr {
    bin(op, OpTy::Int, a, b)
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

/// The type of an implementation of Clock's `sleep`: `fn(Int) -> Int`.
fn sleep_ty(m: &mut Module, suspends: bool) -> TypeId {
    m.intern(fn_ty(vec![TypeId::INT], TypeId::INT, suspends))
}

/// `effect Clock { suspend fn sleep(ms: Int) -> Int }`.
fn clock(m: &mut Module) -> EffectId {
    m.add_effect(EffectDef::new(
        "Clock",
        vec![OpDef::suspend("sleep", vec![TypeId::INT], TypeId::INT)],
    ))
}

/// The function of `handler Name: Clock { fn sleep(ms) { body(ms) } }`. `suspends` is whether the
/// implementation may suspend.
fn clock_handler(
    m: &mut Module,
    clock: EffectId,
    name: &str,
    suspends: bool,
    body: impl FnOnce(&mut Module, Local) -> Expr,
) -> FnId {
    let f = m.declare(name, false);
    let ms = m.local("ms", TypeId::INT);
    let body = body(m, ms);
    let op_ty = sleep_ty(m, suspends);
    let implementation = if suspends {
        suspend_lambda(vec![ms], op_ty, body)
    } else {
        lambda(vec![ms], op_ty, body)
    };
    m.define(
        f,
        vec![],
        m.handler_type(clock),
        Expr::Handler {
            name: name.into(),
            effect: clock,
            ops: vec![implementation],
        },
    );
    f
}

/// `h.sleep(ms)`．
fn sleep(h: Local, clock: EffectId, ms: i32) -> Expr {
    call_op(var(h), clock, 0, vec![int(ms)], false, true)
}

/// An `@external suspend fn` that resolves with its argument.
fn resolve(m: &mut Module) -> FnId {
    external(
        m,
        "resolve",
        "Promise.resolve",
        vec![TypeId::INT],
        TypeId::INT,
        true,
    )
}

/// An `@external suspend fn` whose Promise never settles (the harness defines it).
fn never(m: &mut Module) -> FnId {
    external(m, "never", "hostNever", vec![], TypeId::INT, true)
}

/// An external function calling the host function `path` (a global reference). With `suspends`,
/// it is an `@external suspend fn`.
fn external(
    m: &mut Module,
    name: &str,
    path: &str,
    params: Vec<TypeId>,
    ret: TypeId,
    suspends: bool,
) -> FnId {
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
    m.functions[f].suspends = suspends;
    f
}

/// `export suspend fn main() -> Int { with H { body(h) } }`．
fn suspend_main(
    m: &mut Module,
    clock: EffectId,
    handler: FnId,
    body: impl FnOnce(&mut Module, Local) -> Expr,
) {
    let h = m.local("h", m.handler_type(clock));
    let body = body(m, h);
    let main = m.declare("main", true);
    m.functions[main].suspends = true;
    m.define(
        main,
        vec![],
        TypeId::INT,
        Expr::With {
            binds: vec![WithBind::new(h, call(handler, vec![]))],
            body: Box::new(body),
        },
    );
}

#[test]
fn an_implementation_that_does_not_wait_does_not_suspend() {
    // The caller goes on at once with the result. Suspending calls inside a 100,000-iteration self
    // tail call loop do not grow the stack. The loop never waits, so it finishes inside `$start`.
    let mut m = scheduled::module();
    let clock = clock(&mut m);
    let instant = clock_handler(&mut m, clock, "InstantClock", false, |_, ms| var(ms));

    // suspend fn count(h, n, acc) = if n == 0 { acc } else { count(h, n - 1, acc + h.sleep(1)) }
    let count = m.declare("count", false);
    m.functions[count].suspends = true;
    let (h, n, acc) = (
        m.local("h", m.handler_type(clock)),
        m.local("n", TypeId::INT),
        m.local("acc", TypeId::INT),
    );
    m.define(
        count,
        vec![h, n, acc],
        TypeId::INT,
        if_(
            bin(BinOp::Eq, OpTy::Int, var(n), int(0)),
            var(acc),
            call_suspends(
                count,
                vec![
                    var(h),
                    int_op(BinOp::Sub, var(n), int(1)),
                    int_op(BinOp::Add, var(acc), sleep(h, clock, 1)),
                ],
            ),
        ),
    );
    suspend_main(&mut m, clock, instant, |_, h| {
        call_suspends(count, vec![var(h), int(100_000), int(0)])
    });
    assert_eq!(run("immediate", m), "sync 100000\n");
}

#[test]
fn a_waiting_implementation_returns_its_result() {
    // An implementation that waits for the host returns its result to the suspended caller. The same
    // holds for a handler taken from the evidence table, and across a suspending function call.
    let mut m = scheduled::module();
    let clock = clock(&mut m);
    let resolve = resolve(&mut m);
    let js_clock = clock_handler(&mut m, clock, "JsClock", true, |_, ms| {
        call_suspends(resolve, vec![var(ms)])
    });

    // suspend fn wait(ev) = { clock <- Clock; clock.sleep(5) + clock.sleep(7) }
    let wait = m.declare("wait", false);
    m.functions[wait].suspends = true;
    let ev = m.local("ev", TypeId::EVIDENCE);
    let use_clock = || Expr::Use {
        ctx: Box::new(var(ev)),
        effect: clock,
    };
    m.define(
        wait,
        vec![ev],
        TypeId::INT,
        int_op(
            BinOp::Add,
            call_op(use_clock(), clock, 0, vec![int(5)], false, true),
            call_op(use_clock(), clock, 0, vec![int(7)], false, true),
        ),
    );
    suspend_main(&mut m, clock, js_clock, |m, h| {
        let ctx = m.local("ev", TypeId::EVIDENCE);
        let_(
            ctx,
            Expr::Provide {
                base: None,
                bindings: vec![(clock, var(h))],
            },
            int_op(BinOp::Mul, call_suspends(wait, vec![var(ctx)]), int(2)),
        )
    });
    assert_eq!(run("waiting", m), "async 24\n");
}

#[test]
fn a_wait_that_never_ends_is_a_defect() {
    // When the event loop empties, the host completes nothing more: a defect where main waits.
    let mut m = scheduled::module();
    let clock = clock(&mut m);
    let never = never(&mut m);
    let never = clock_handler(&mut m, clock, "NeverClock", true, |_, _| {
        call_suspends(never, vec![])
    });
    suspend_main(&mut m, clock, never, |_, h| sleep(h, clock, 1));
    assert_eq!(
        run("never_ends", m),
        "async defect: the host will not complete `never`\nnote: a task waits for `never`\n"
    );
}

#[test]
fn failing_operation_fails_at_the_call() {
    // An operation implementation that fails returns the failure to the
    // operation's caller (the call's `fails` is true).
    let mut m = scheduled::module();
    let oops = m.add_enum(EnumDef {
        name: "Oops".into(),
        params: 0,
        variants: vec![VariantDef::unit("Oops")],
        error: true,
        external: false,
    });
    let oops = CtorRef {
        enum_id: oops,
        variant: 0,
    };
    let clock = clock(&mut m);
    let failing = clock_handler(&mut m, clock, "FailingClock", false, |_, _| {
        fail(ctor(oops, vec![]))
    });
    suspend_main(&mut m, clock, failing, |_, h| {
        int_op(
            BinOp::Add,
            escape(
                call_op(var(h), clock, 0, vec![int(1)], true, true),
                vec![arm(p_ctor(oops, vec![]), int(40))],
            ),
            call_op(var(h), clock, 0, vec![int(1)], true, true),
        )
    });
    assert_eq!(run("failing_operation", m), "sync error: Oops\n");
}

#[test]
fn external_promises_are_awaited() {
    // `@external suspend fn` awaits the Promise the host returns (spec 12.2).
    let mut m = scheduled::module();
    let resolve = external(
        &mut m,
        "resolve",
        "Promise.resolve",
        vec![TypeId::INT],
        TypeId::INT,
        true,
    );
    let main = m.declare("main", true);
    m.functions[main].suspends = true;
    m.define(
        main,
        vec![],
        TypeId::INT,
        int_op(BinOp::Add, call_suspends(resolve, vec![int(41)]), int(1)),
    );
    assert_eq!(run("external_promise", m), "async 42\n");
}

#[test]
fn rejected_promises_are_defects() {
    // A rejected Promise is a defect (spec 12.5). A reason that is not an Error shows as
    // `uncaught exception: …`.
    let mut m = scheduled::module();
    let reject = external(
        &mut m,
        "reject",
        "Promise.reject",
        vec![TypeId::STRING],
        TypeId::UNIT,
        true,
    );
    let main = m.declare("main", true);
    m.functions[main].suspends = true;
    m.define(
        main,
        vec![],
        TypeId::UNIT,
        call_suspends(reject, vec![string("boom")]),
    );
    assert_eq!(
        run("rejected_promise", m),
        "async defect: uncaught exception: boom\n"
    );
}

#[test]
fn suspending_function_values() {
    // A function value called by a suspending call may or may not suspend. A suspending operation
    // implementation (a generator) may await a Promise.
    let mut m = scheduled::module();
    let clock = clock(&mut m);
    let resolve = resolve(&mut m);
    // fn sleep(ms) { resolve(ms) * 10 }
    let awaiting = clock_handler(&mut m, clock, "AwaitingClock", true, |_, ms| {
        int_op(BinOp::Mul, call_suspends(resolve, vec![var(ms)]), int(10))
    });

    // suspend fn apply(f) = f()
    let apply = m.declare("apply", false);
    m.functions[apply].suspends = true;
    let f = m.local("f", fn_ty(vec![], TypeId::INT, true));
    m.define(
        apply,
        vec![f],
        TypeId::INT,
        call_value_suspends(var(f), vec![]),
    );

    suspend_main(&mut m, clock, awaiting, |m, h| {
        let suspending = m.intern(fn_ty(vec![], TypeId::INT, true));
        let immediate = m.intern(fn_ty(vec![], TypeId::INT, false));
        int_op(
            BinOp::Add,
            call_suspends(
                apply,
                vec![suspend_lambda(vec![], suspending, sleep(h, clock, 4))],
            ),
            call_suspends(apply, vec![lambda(vec![], immediate, int(2))]),
        )
    });
    assert_eq!(run("function_values", m), "async 42\n");
}

#[test]
fn functions_without_the_mark_are_unchanged() {
    // Unmarked functions are not generators, and `$start` is not exported.
    let mut m = Module::new();
    let main = m.declare("main", true);
    m.define(main, vec![], TypeId::INT, int(1));
    assert_well_typed(&m);
    let js = emit_module(
        &m,
        &Options {
            runtime: RuntimeMode::Import(None),
        },
    );
    assert!(js.contains("function main() {"), "{js}");
    assert!(js.contains("export { main };"), "{js}");
    assert!(!js.contains("$start"), "{js}");
}

#[test]
fn immediate_contexts_run_suspending_calls_in_place() {
    // Suspending calls can appear in a non-suspending function (R is Immediate) inside a `with`
    // of a handler that does not wait (spec 8.7). They run to completion on the spot; one that
    // waits is exhausted.
    let mut m = scheduled::module();
    let clock_effect = clock(&mut m);
    let instant = clock_handler(&mut m, clock_effect, "InstantClock", false, |_, ms| var(ms));
    // suspend fn twice(h) = h.sleep(20) + h.sleep(1)
    let twice = m.declare("twice", false);
    m.functions[twice].suspends = true;
    let h = m.local("h", m.handler_type(clock_effect));
    m.define(
        twice,
        vec![h],
        TypeId::INT,
        int_op(
            BinOp::Add,
            sleep(h, clock_effect, 20),
            sleep(h, clock_effect, 1),
        ),
    );
    let h = m.local("h", m.handler_type(clock_effect));
    let twice = scheduled::in_place(&mut m, TypeId::INT, call_suspends(twice, vec![var(h)]));
    let once = scheduled::in_place(&mut m, TypeId::INT, sleep(h, clock_effect, 21));
    let main = m.declare("main", true);
    m.define(
        main,
        vec![],
        TypeId::INT,
        Expr::With {
            binds: vec![WithBind::new(h, call(instant, vec![]))],
            body: Box::new(int_op(BinOp::Add, twice, once)),
        },
    );
    assert_eq!(run("sync_in_place", m), "42\n");

    let mut m = scheduled::module();
    let clock_effect = clock(&mut m);
    let never = never(&mut m);
    let never = clock_handler(&mut m, clock_effect, "NeverClock", true, |_, _| {
        call_suspends(never, vec![])
    });
    let h = m.local("h", m.handler_type(clock_effect));
    let waits = scheduled::in_place(&mut m, TypeId::INT, sleep(h, clock_effect, 1));
    let main = m.declare("main", true);
    m.define(
        main,
        vec![],
        TypeId::INT,
        Expr::With {
            binds: vec![WithBind::new(h, call(never, vec![]))],
            body: Box::new(waits),
        },
    );
    assert_eq!(
        run("sync_never_ends", m),
        "defect: deadlock\nnote: a task waits for `never`\n"
    );
}

/// Inside a suspending external wrapper (`function*`), `@external(js, "yield")` must become
/// `globalThis["yield"](...)` rather than a `yield (...)` expression.
#[test]
fn external_suspend_global_yield_is_called_via_global_this() {
    let mut m = scheduled::module();
    let f = m.declare("call_yield", false);
    m.functions[f].suspends = true;
    let p = m.local("x", TypeId::INT);
    m.define_external(
        f,
        vec![p],
        TypeId::INT,
        External {
            bindings: vec![ExternalBinding {
                target: "js".into(),
                host: HostRef::Global("yield".into()),
            }],
            pure: false,
        },
    );
    let main = m.declare("main", true);
    m.functions[main].suspends = true;
    m.define(main, vec![], TypeId::INT, call_suspends(f, vec![int(41)]));

    tail::loopify(&mut m);
    assert_well_typed(&m);
    let m = scheduled::reached(&m);
    let js = emit_module(
        &m,
        &Options {
            runtime: RuntimeMode::Import(None),
        },
    );
    assert!(js.contains(r#"globalThis["yield"]("#), "{js}");

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("codegen-js-suspend")
        .join("external_suspend_yield");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.mjs"), &js).unwrap();
    std::fs::write(dir.join(RUNTIME_FILE), RUNTIME).unwrap();
    let harness = format!("globalThis[\"yield\"] = async (n) => n + 1;\n{HARNESS}");
    std::fs::write(dir.join("harness.mjs"), harness).unwrap();
    let out = Command::new("node")
        .arg("harness.mjs")
        .current_dir(&dir)
        .output()
        .expect("cannot start node");
    assert!(
        out.status.success(),
        "node failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stderr),
        js
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "async 42\n");
}
