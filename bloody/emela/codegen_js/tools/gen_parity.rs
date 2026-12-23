//! Writes the expected JS of the Blood port's parity tests (`tests/parity_tests.blood`): each
//! module is built here through `emela_core::build` and emitted with the Rust backend; the Blood
//! test builds the same module with `emela.core.build` and compares byte for byte.
//!
//! Every local is allocated in its own `let`, in the same order as the Blood builder, so that the
//! numbering (which the JS names carry) is the same.
//!
//! Usage: make a scratch crate outside this repository with this file as `src/main.rs` and
//!
//! ```toml
//! [package]
//! name = "parity"
//! version = "0.0.0"
//! edition = "2024"
//!
//! [workspace]
//!
//! [dependencies]
//! emela-core = { path = "<repo>/crates/emela-core" }
//! emela-codegen-js = { path = "<repo>/crates/emela-codegen-js" }
//! ```
//!
//! then `cargo gc run -- <repo>/bloody/emela/codegen_js/testdata`.

use emela_codegen_js::*;
use emela_core::build::*;
use emela_core::*;

const INT: TypeId = TypeId::INT;
const UNIT: TypeId = TypeId::UNIT;
const STRING: TypeId = TypeId::STRING;
const BOOL: TypeId = TypeId::BOOL;

fn import() -> Options {
    Options { runtime: RuntimeMode::Import(None) }
}

fn ext(m: &mut Module, name: &str, host: HostRef, params: Vec<TypeId>, ret: TypeId, suspends: bool) -> FnId {
    let f = m.declare(name, false);
    let mut ps = Vec::new();
    for t in params {
        let l = m.local("x", t);
        ps.push(l);
    }
    m.define_external(f, ps, ret, External { bindings: vec![ExternalBinding { target: "js".into(), host }] });
    m.functions[f].suspends = suspends;
    f
}

fn fn_type(params: Vec<TypeId>, ret: TypeId, fails: bool, suspends: bool, ev: bool) -> FnType {
    FnType { params, ret, fails, suspends, ev, uses: false, sets: None }
}

/// Effects, handlers, evidence, `with` with releases, external functions of every kind and host
/// exports.
fn effects() -> String {
    let mut m = Module::new();
    let oops_id = m.add_enum(EnumDef { name: "Oops".into(), params: 0, variants: vec![VariantDef::unit("Oops")], error: true, external: false });
    let oops = CtorRef { enum_id: oops_id, variant: 0 };
    let console = m.add_effect(EffectDef::new(
        "Console",
        vec![OpDef::new("print_line", vec![STRING], UNIT), OpDef::new("__proto__", vec![INT], INT).failing()],
    ));
    let state = m.add_effect(EffectDef {
        name: "State.State[Int]".into(),
        decl: "State.State".into(),
        args: vec![INT],
        ops: vec![OpDef::new("get", vec![], INT), OpDef::suspend("put", vec![INT], UNIT)],
        label_of: None,
        display: None,
    });
    let audit = m.add_effect(EffectDef {
        name: "Audit".into(),
        decl: "Audit".into(),
        args: vec![],
        ops: vec![OpDef::new("print_line", vec![STRING], UNIT), OpDef::new("__proto__", vec![INT], INT).failing()],
        label_of: Some(console),
        display: None,
    });

    // External functions.
    let log = ext(&mut m, "log", HostRef::Global("console.log".into()), vec![STRING], UNIT, false);
    let odd = ext(&mut m, "odd", HostRef::Global("globalThis.my-lib.run".into()), vec![INT], INT, false);
    let named = ext(&mut m, "read", HostRef::Import { module: HostModule::Named("node:fs".into()), name: "readFileSync".into() }, vec![STRING], STRING, false);
    let named2 = ext(&mut m, "read2", HostRef::Import { module: HostModule::Named("node:fs".into()), name: "readFileSync".into() }, vec![STRING], STRING, false);
    let file = ext(&mut m, "ffi", HostRef::Import { module: HostModule::File("/tmp/dir with space/ffi ü.mjs".into()), name: "my-name".into() }, vec![], INT, false);
    let bundled = ext(&mut m, "now", HostRef::Import { module: HostModule::Bundled("std/clock.mjs".into()), name: "now".into() }, vec![], TypeId::UINT64, false);
    let bytes = ext(&mut m, "bytes", HostRef::Global("makeBytes".into()), vec![TypeId::UINT8, TypeId::UINT], TypeId::BYTES, false);
    let arr_u8 = m.intern(Type::Array(TypeId::UINT8));
    let arr_arr = m.intern(Type::Array(arr_u8));
    let arrays = ext(&mut m, "arrays", HostRef::Global("arrays".into()), vec![arr_arr], arr_arr, false);
    let cb_ty = m.intern(Type::Fn(fn_type(vec![STRING, TypeId::UINT], TypeId::UINT8, false, false, false)));
    let cb_outer = m.intern(Type::Fn(fn_type(vec![cb_ty], STRING, false, false, false)));
    let callbacks = ext(&mut m, "callbacks", HostRef::Global("callbacks".into()), vec![cb_ty, cb_outer], cb_ty, false);
    let fetch_text = ext(&mut m, "fetch_text", HostRef::Global("fetchText".into()), vec![STRING], STRING, true);
    let sleep_host = ext(&mut m, "sleep_host", HostRef::Global("sleep".into()), vec![INT], UNIT, true);
    let wasm_only = m.declare("wasm_only", false);
    let wo_x = m.local("x", INT);
    m.define_external(wasm_only, vec![wo_x], INT, External { bindings: vec![ExternalBinding { target: "wasm".into(), host: HostRef::Global("f".into()) }] });

    // handler Doubler: Console and a State handler.
    let doubler = m.declare("Doubler", false);
    let text = m.local("text", STRING);
    let n = m.local("n", INT);
    let print_ty = m.fn_type(vec![STRING], UNIT);
    let proto_ty = m.func(fn_type(vec![INT], INT, true, false, false));
    let handler = Expr::Handler {
        name: "Doubler".into(),
        effect: console,
        ops: vec![
            lambda(vec![text], print_ty, call(log, vec![var(text)])),
            lambda(vec![n], proto_ty, if_(bin(BinOp::Gt, OpTy::Int, var(n), int(0)), bin(BinOp::Mul, OpTy::Int, var(n), int(2)), fail(ctor(oops, vec![])))),
        ],
    };
    m.define(doubler, vec![], Type::Handler(console), handler);

    let cell = m.declare("Cell", false);
    let v = m.local("v", INT);
    let resume_fn = m.func(fn_type(vec![UNIT], UNIT, false, false, false));
    let resume = m.local("resume", resume_fn);
    let get_ty = m.fn_type(vec![], INT);
    let resume_ty = m.fn_type(vec![UNIT], UNIT);
    let put_ty = m.fn_type(vec![INT, resume_ty], UNIT);
    let cell_handler = Expr::Handler {
        name: "Cell".into(),
        effect: state,
        ops: vec![lambda(vec![], get_ty, int(7)), lambda(vec![v, resume], put_ty, call_value(var(resume), vec![unit()]))],
    };
    m.define(cell, vec![], Type::Handler(state), cell_handler);

    // fn greet(ev) = (use Console).print_line("hi"); (use Audit).__proto__(1) + (use State).get()
    let greet = m.declare("greet", false);
    let ev = m.local("ev", TypeId::EVIDENCE);
    let u1 = m.local("u", UNIT);
    m.define(
        greet,
        vec![ev],
        INT,
        let_(
            u1,
            call_op(Expr::Use { ctx: Box::new(var(ev)), effect: console }, console, 0, vec![string("hi")], false, false),
            bin(
                BinOp::Add,
                OpTy::Int,
                call_op(Expr::Use { ctx: Box::new(var(ev)), effect: audit }, audit, 1, vec![int(1)], true, false),
                call_op(Expr::Use { ctx: Box::new(var(ev)), effect: state }, state, 0, vec![], false, false),
            ),
        ),
    );

    // export suspend fn main() = with h = Doubler, s = Cell, ev = {..}, r = Doubler (release
    // that suspends), c = cleanup { ... }
    let main = m.declare("main", true);
    m.functions[main].suspends = true;
    let h = m.local("h", Type::Handler(console));
    let s = m.local("s", Type::Handler(state));
    let ctx = m.local("ev", TypeId::EVIDENCE);
    let ctx2 = m.local("ev", TypeId::EVIDENCE);
    let r = m.local("r", Type::Handler(console));
    let c = m.local("c", UNIT);
    let u2 = m.local("u", UNIT);
    let u3 = m.local("u", UNIT);
    let body = let_(
        u2,
        call_op(var(s), state, 1, vec![int(3)], false, true),
        let_(
            u3,
            call_suspends(sleep_host, vec![int(5)]),
            bin(
                BinOp::Add,
                OpTy::Int,
                call_fails(greet, vec![var(ctx2)]),
                bin(
                    BinOp::Add,
                    OpTy::Int,
                    call(odd, vec![call(file, vec![])]),
                    builtin(Builtin::StringLength, vec![call_suspends(fetch_text, vec![call(named, vec![string("a")])])]),
                ),
            ),
        ),
    );
    m.define(
        main,
        vec![],
        INT,
        Expr::With {
            binds: vec![
                WithBind::new(h, call(doubler, vec![])),
                WithBind::new(s, call(cell, vec![])),
                WithBind::new(ctx, Expr::Provide { base: None, bindings: vec![(console, var(h)), (audit, var(h))] }),
                WithBind::new(ctx2, Expr::Provide { base: Some(Box::new(var(ctx))), bindings: vec![(state, var(s))] }),
                WithBind::managed(r, call(doubler, vec![]), "Doubler", call_suspends(sleep_host, vec![int(1)])),
                WithBind::cleanup(c, unit(), "Pool", call(log, vec![string("bye")])),
            ],
            body: Box::new(body),
        },
    );

    // Host exports.
    let run = m.declare("run", true);
    let a = m.local("a", TypeId::BYTES);
    let b = m.local("b", TypeId::UINT);
    m.define(run, vec![a, b], arr_u8, call(arrays, vec![list(INT, vec![])]));
    m.functions[run].host_exports = vec![
        HostExport { target: "js".into(), interface: None, name: "run".into() },
        HostExport { target: "js".into(), interface: None, name: "my-run".into() },
        HostExport { target: "js".into(), interface: None, name: "default".into() },
        HostExport { target: "wasm".into(), interface: None, name: "run".into() },
    ];
    let fetch = m.declare("fetch", true);
    m.functions[fetch].suspends = true;
    let req = m.local("req", STRING);
    m.define(fetch, vec![req], STRING, call_suspends(fetch_text, vec![var(req)]));
    m.functions[fetch].host_exports = vec![HostExport { target: "js".into(), interface: Some("default".into()), name: "fetch".into() }];
    let handle = m.declare("handle", true);
    let cb = m.local("cb", cb_ty);
    m.define(handle, vec![cb], cb_ty, call(callbacks, vec![var(cb), lambda(vec![], cb_outer, string("x"))]));
    m.functions[handle].host_exports = vec![HostExport { target: "js".into(), interface: Some("default".into()), name: "handle-it".into() }];
    let ticks = m.declare("ticks", true);
    m.functions[ticks].suspends = true;
    let tn = m.local("n", TypeId::UINT64);
    m.define(ticks, vec![tn], TypeId::UINT64, call(bundled, vec![]));
    m.functions[ticks].host_exports = vec![HostExport { target: "js".into(), interface: None, name: "ticks".into() }];
    let _ = (named2, bytes, wasm_only);
    m.http_service = true;
    emit_module(&m, &import())
}

/// Every fiber operation, suspending calls in and out of generators, and Exit and CauseKind.
fn fibers() -> String {
    let mut m = Module::new();
    let a = m.type_param(0);
    let cause = m.add_enum(EnumDef { name: "Cause".into(), params: 1, variants: vec![], error: false, external: true });
    let cause_a = m.enum_type(cause, vec![a]);
    let exit = m.add_enum(EnumDef {
        name: "Exit".into(),
        params: 1,
        variants: vec![VariantDef::positional("Success", vec![a]), VariantDef::positional("Failure", vec![cause_a])],
        error: false,
        external: false,
    });
    let kind = m.add_enum(EnumDef { name: "CauseKind".into(), params: 0, variants: vec![VariantDef::unit("Fail"), VariantDef::unit("Die")], error: false, external: false });
    let _ = m.option_enum();
    let clock = m.add_effect(EffectDef::new("Clock", vec![OpDef::suspend("sleep", vec![INT], INT), OpDef::new("now", vec![], INT)]));
    let deferred = m.add_effect(EffectDef { display: Some("<deferred>".into()), ..EffectDef::new("Deferred", vec![]) });

    // suspend fn tick(n) = n
    let tick = m.declare("tick", false);
    m.functions[tick].suspends = true;
    let tn = m.local("n", INT);
    m.define(tick, vec![tn], INT, var(tn));

    // fn sync_user(h, f) = tick(1) + h.sleep(2) + h.now() + f(3), run in place
    let sync_user = m.declare("sync_user", false);
    let sh = m.local("h", Type::Handler(clock));
    let sf_ty = m.func(fn_type(vec![INT], INT, false, true, false));
    let sf = m.local("f", sf_ty);
    let sd = m.local("d", TypeId::ANY);
    let sv = m.local("v", INT);
    m.define(
        sync_user,
        vec![sh, sf, sd],
        INT,
        let_(
            sv,
            fiber(FiberOp::DeferredAwait, vec![var(sd)]),
            bin(
                BinOp::Add,
                OpTy::Int,
                bin(
                    BinOp::Add,
                    OpTy::Int,
                    call_suspends(tick, vec![int(1)]),
                    call_op(var(sh), clock, 0, vec![int(2)], false, true),
                ),
                bin(
                    BinOp::Add,
                    OpTy::Int,
                    call_op(var(sh), clock, 1, vec![], false, true),
                    bin(BinOp::Add, OpTy::Int, call_value_suspends(var(sf), vec![int(3)]), fiber(FiberOp::Attempt { exit, suspends: true }, vec![var(sf)])),
                ),
            ),
        ),
    );

    let main = m.declare("main", true);
    m.functions[main].suspends = true;
    let s = m.local("s", TypeId::FIBER_SCOPE);
    let bg = m.local("bg", TypeId::FIBER_SCOPE);
    let t = m.local("t", TypeId::ANY);
    let d = m.local("d", TypeId::ANY);
    let sem = m.local("sem", TypeId::ANY);
    let q = m.local("q", TypeId::ANY);
    let x = m.local("x", INT);
    let ex = m.local("ex", TypeId::ANY);
    let c = m.local("c", TypeId::ANY);
    let u = m.local("u", UNIT);
    let body_ty = m.func(fn_type(vec![TypeId::FIBER_SCOPE], INT, true, true, false));
    let task_ty = m.func(fn_type(vec![], INT, false, true, false));
    let thunk_ty = m.func(fn_type(vec![], INT, false, false, false));
    let steps = vec![
        (t, fiber(FiberOp::Fork, vec![var(s), suspend_lambda(vec![], task_ty, call_suspends(tick, vec![int(1)]))])),
        (d, fiber(FiberOp::Deferred, vec![])),
        (sem, fiber(FiberOp::Semaphore, vec![int(2)])),
        (q, fiber(FiberOp::Queue, vec![int(4)])),
        (u, fiber(FiberOp::Acquire, vec![var(sem), int(1)])),
    ];
    let mut body = bin(
        BinOp::Add,
        OpTy::Int,
        fiber(FiberOp::Join, vec![var(t)]),
        bin(BinOp::Add, OpTy::Int, fiber(FiberOp::Available, vec![var(sem)]), fiber(FiberOp::Size, vec![var(q)])),
    );
    let tail_steps = vec![
        fiber(FiberOp::Complete, vec![var(d), int(1)]),
        fiber(FiberOp::DeferredAwait, vec![var(d)]),
        fiber(FiberOp::Poll, vec![var(d)]),
        fiber(FiberOp::TryAcquire, vec![var(sem), int(1)]),
        fiber(FiberOp::Release, vec![var(sem), int(1)]),
        fiber(FiberOp::Offer, vec![var(q), int(5)]),
        fiber(FiberOp::Take, vec![var(q)]),
        fiber(FiberOp::TryOffer, vec![var(q), int(6)]),
        fiber(FiberOp::QueuePoll, vec![var(q)]),
        fiber(FiberOp::Close, vec![var(q)]),
    ];
    let mut discards = Vec::new();
    for _ in 0..tail_steps.len() {
        let l = m.local("_", TypeId::ANY);
        discards.push(l);
    }
    for (l, e) in discards.into_iter().zip(tail_steps).rev() {
        body = let_(l, e, body);
    }
    for (l, e) in steps.into_iter().rev() {
        body = let_(l, e, body);
    }
    let group = fiber(FiberOp::Scope { fails: true, background: false }, vec![suspend_lambda(vec![s], body_ty, body)]);
    let bg_body = fiber(FiberOp::Scope { fails: false, background: true }, vec![suspend_lambda(vec![bg], body_ty, int(0))]);
    let attempt_now = fiber(FiberOp::Attempt { exit, suspends: false }, vec![lambda(vec![], thunk_ty, int(1))]);
    let attempt_later = fiber(FiberOp::Attempt { exit, suspends: true }, vec![suspend_lambda(vec![], task_ty, call_suspends(tick, vec![int(2)]))]);
    let causes = let_(
        c,
        fiber(FiberOp::CauseToString, vec![var(ex)]),
        bin(
            BinOp::Add,
            OpTy::Int,
            fiber(FiberOp::CauseKind { kind }, vec![var(ex)]),
            fiber(FiberOp::CauseRaise { fails: true }, vec![var(ex)]),
        ),
    );
    m.define(
        main,
        vec![],
        INT,
        let_(
            x,
            bin(BinOp::Add, OpTy::Int, group, bg_body),
            let_(ex, attempt_now, bin(BinOp::Add, OpTy::Int, attempt_later, causes)),
        ),
    );
    let _ = (deferred, sync_user);
    emit_module(&m, &import())
}

/// Escapes with wildcards, guards, repeated errors and failures in arms and lambdas; errors shown
/// by an impl, by structure and by name.
fn errors() -> String {
    let mut m = Module::new();
    let not_found = m.add_enum(EnumDef { name: "NotFound".into(), params: 0, variants: vec![VariantDef::named("NotFound", vec![("id", INT), ("__proto__", STRING)])], error: true, external: false });
    let denied = m.add_enum(EnumDef { name: "Auth.Denied".into(), params: 0, variants: vec![VariantDef::unit("Denied")], error: true, external: false });
    let timeout = m.add_enum(EnumDef { name: "Timeout".into(), params: 0, variants: vec![VariantDef::positional("Timeout", vec![INT])], error: true, external: false });
    let nf = CtorRef { enum_id: not_found, variant: 0 };
    let dn = CtorRef { enum_id: denied, variant: 0 };
    let to = CtorRef { enum_id: timeout, variant: 0 };
    let show_timeout = m.declare("show_timeout", false);
    let st = m.local("t", Type::Enum(timeout, vec![]));
    m.define(show_timeout, vec![st], STRING, string("timed out"));
    m.error_display.insert(not_found, ErrorDisplay::Structure);
    m.error_display.insert(timeout, ErrorDisplay::Impl(show_timeout));

    // fn find(id) = if id > 0 then id else if id == 0 then fail NotFound(id, "x") else fail Denied
    let find = m.declare("find", false);
    m.functions[find].fails = true;
    let id = m.local("id", INT);
    m.define(
        find,
        vec![id],
        INT,
        if_(
            bin(BinOp::Gt, OpTy::Int, var(id), int(0)),
            var(id),
            if_(
                bin(BinOp::Eq, OpTy::Int, var(id), int(0)),
                fail(ctor(nf, vec![var(id), string("x")])),
                if_(bin(BinOp::Lt, OpTy::Int, var(id), int(-10)), fail(ctor(to, vec![var(id)])), fail(ctor(dn, vec![]))),
            ),
        ),
    );

    let main = m.declare("main", true);
    let i1 = m.local("id", INT);
    let i2 = m.local("id", INT);
    let k = m.local("k", STRING);
    let n = m.local("n", INT);
    let y = m.local("y", INT);
    let f_ty = m.func(fn_type(vec![INT], INT, true, false, false));
    let inner = escape(
        bin(BinOp::Add, OpTy::Int, call_fails(find, vec![int(1)]), call_fails(find, vec![int(2)])),
        vec![
            arm_if(p_ctor(nf, vec![Pat::Bind(i1), Pat::Wild]), bin(BinOp::Gt, OpTy::Int, var(i1), int(3)), var(i1)),
            arm(p_ctor(nf, vec![Pat::Lit(Lit::Int(0)), Pat::Bind(k)]), builtin(Builtin::StringLength, vec![var(k)])),
            arm(p_ctor(nf, vec![Pat::Wild, Pat::Wild]), int(5)),
            arm(p_ctor(nf, vec![Pat::Bind(i2), Pat::Wild]), var(i2)),
            arm(p_ctor(dn, vec![]), fail(ctor(to, vec![int(9)]))),
        ],
    );
    let lam = lambda(vec![y], f_ty, escape(call_fails(find, vec![var(y)]), vec![arm(Pat::Wild, int(0))]));
    let outer = escape(
        let_(n, inner, bin(BinOp::Add, OpTy::Int, var(n), call_value_fails(lam, vec![int(4)]))),
        vec![arm(p_ctor(to, vec![Pat::Wild]), int(-1))],
    );
    m.define(main, vec![], INT, if_(bool(true), call_fails(find, vec![outer]), int(0)));
    emit_module(&m, &import())
}

/// Asserts of every form with locations, and the show functions of the types they show.
fn asserts() -> String {
    let mut m = Module::new();
    let pair = m.add_enum(EnumDef {
        name: "Pair".into(),
        params: 2,
        variants: vec![VariantDef::named("Pair", vec![("first", TypeId::ANY), ("second", TypeId::ANY)])],
        error: false,
        external: false,
    });
    let p0 = m.type_param(0);
    let p1 = m.type_param(1);
    m.enums[pair].variants[0].tys = vec![p0, p1];
    let shape = m.add_enum(EnumDef {
        name: "Shape".into(),
        params: 0,
        variants: vec![
            VariantDef::positional("Circle", vec![TypeId::FLOAT]),
            VariantDef::named("Rect", vec![("w", TypeId::FLOAT), ("h", TypeId::FLOAT)]),
            VariantDef::unit("Empty"),
        ],
        error: false,
        external: false,
    });
    let sem = m.add_enum(EnumDef { name: "Std.Semaphore.Semaphore".into(), params: 0, variants: vec![], error: false, external: true });
    let opt = m.option_enum();
    let some = m.some_ctor();
    let opt_int = m.enum_type(opt, vec![INT]);
    let shape_ty = m.enum_type(shape, vec![]);
    let list_shape = m.list(shape_ty);
    let arr_str = m.intern(Type::Array(STRING));
    let tuple = m.tuple(vec![TypeId::INT64, TypeId::UINT8, TypeId::BYTES]);
    let pair_ty = m.enum_type(pair, vec![opt_int, list_shape]);
    let sem_ty = m.enum_type(sem, vec![]);
    let deferred = m.add_effect(EffectDef { display: Some("<deferred>".into()), ..EffectDef::new("Deferred", vec![]) });
    let handler_ty = m.handler(deferred);
    let fn_t = m.fn_type(vec![], INT);
    let set_ty = m.intern(Type::Set(SetSummary::default()));
    let pair_set = m.enum_type(pair, vec![set_ty, UNIT]);

    let main = m.declare("main", true);
    let a = m.local("a", pair_ty);
    let b = m.local("b", pair_ty);
    let h = m.local("h", handler_ty);
    let sm = m.local("sem", sem_ty);
    let ps = m.local("ps", pair_set);
    let mut units = Vec::new();
    for _ in 0..12 {
        let l = m.local("u", UNIT);
        units.push(l);
    }
    let at = |s: &str| Some(format!("main.emel:{s}"));
    let pv = ctor_ty(CtorRef { enum_id: pair, variant: 0 }, vec![opt_int, list_shape], vec![
        ctor_ty(some, vec![INT], vec![int(1)]),
        list(shape_ty, vec![ctor(CtorRef { enum_id: shape, variant: 0 }, vec![float(1.5)]), ctor(CtorRef { enum_id: shape, variant: 2 }, vec![])]),
    ]);
    let asserts = vec![
        Assert::at(Assert::compare(BinOp::Eq, OpTy::Int, INT, int(1), int(2), "1 == 2"), at("1:1")),
        Assert::at(Assert::compare(BinOp::Ne, OpTy::Int64, TypeId::INT64, int64(-3), int64(4), "a != b"), at("2:1")),
        Assert::compare(BinOp::Lt, OpTy::UInt8, TypeId::UINT8, uint8(1), uint8(255), ""),
        Assert::compare(BinOp::Le, OpTy::UInt, TypeId::UINT, uint(1), uint(4294967295), "u <= v"),
        Assert::compare(BinOp::Gt, OpTy::UInt64, TypeId::UINT64, uint64(18446744073709551615), uint64(0), "big"),
        Assert::compare(BinOp::Ge, OpTy::Float, TypeId::FLOAT, float(0.1), float(-0.0), "floats"),
        Assert::compare(BinOp::Eq, OpTy::Structural, tuple, Expr::Tuple(vec![int64(1), uint8(2), builtin(Builtin::BytesFromList, vec![list(TypeId::UINT8, vec![])])]), var(a), "tuples"),
        Assert::at(Assert::compare(BinOp::Eq, OpTy::Structural, pair_ty, var(a), pv, "a == pair"), at("8:3")),
        Assert::at(Assert::shown(call(main, vec![]), BinOp::Lt, arr_str, (b, var(a)), (h, var(a)), "a < b"), at("9:2")),
        Assert::at(Assert::bool(bool(false), "flag"), at("10:5")),
        Assert::bool(builtin_ty(Builtin::Dbg, vec![handler_ty], vec![var(h)]), ""),
        Assert::compare(BinOp::Eq, OpTy::Structural, pair_set, var(ps), var(ps), "sets"),
    ];
    let mut body = builtin_ty(Builtin::Inspect, vec![fn_t], vec![builtin_ty(Builtin::Dbg, vec![sem_ty], vec![var(sm)])]);
    for (l, e) in units.into_iter().zip(asserts).rev() {
        body = let_(l, e, body);
    }
    m.define(main, vec![], STRING, body);
    emit_module(&m, &import())
}

/// Every builtin, operators on every type, literals, string escapes, patterns, loops and the
/// array a loop owns.
fn builtins() -> String {
    let mut m = Module::new();
    let _ = m.option_enum();
    let mut all: Vec<Builtin> = Builtin::ALL.to_vec();
    all.extend([
        Builtin::CellNew,
        Builtin::CellGet,
        Builtin::CellSet,
        Builtin::ShowString,
        Builtin::DebugPrint,
        Builtin::AssertFail,
        Builtin::ArrayGetOr,
        Builtin::ArrayLoadUnchecked,
        Builtin::ArrayMapRange,
    ]);
    let calls_fn = m.declare("calls", false);
    let mut parts = Vec::new();
    for op in all {
        if op == Builtin::ShowNested {
            continue;
        }
        let info = op.info();
        let mut args = Vec::new();
        for i in 0..info.params.len() {
            args.push(int(i as i32));
        }
        let ty_args = vec![STRING; info.ty_params as usize];
        parts.push(Expr::Builtin { op, ty_args, args });
    }
    m.define(calls_fn, vec![], UNIT, Expr::Tuple(parts));

    // Operators.
    let ops_fn = m.declare("ops", false);
    let x = m.local("x", INT);
    let y = m.local("y", INT);
    let mut es = Vec::new();
    let arith = [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Rem];
    let cmps = [BinOp::Eq, BinOp::Ne, BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge];
    for ty in [OpTy::Int, OpTy::Int64, OpTy::UInt8, OpTy::UInt, OpTy::UInt64, OpTy::Float] {
        for op in arith.iter().chain(cmps.iter()) {
            es.push(bin(*op, ty, var(x), var(y)));
        }
    }
    for op in cmps {
        es.push(bin(op, OpTy::String, var(x), var(y)));
        es.push(bin(op, OpTy::Bool, var(x), var(y)));
    }
    es.push(bin(BinOp::Eq, OpTy::Structural, var(x), var(y)));
    es.push(bin(BinOp::Ne, OpTy::Structural, var(x), var(y)));
    es.push(bin(BinOp::And, OpTy::Bool, var(x), var(y)));
    es.push(bin(BinOp::Or, OpTy::Bool, var(x), var(y)));
    es.push(unary(UnOp::Neg, OpTy::Int, var(x)));
    es.push(unary(UnOp::Neg, OpTy::Int64, var(x)));
    es.push(unary(UnOp::Neg, OpTy::Float, var(x)));
    es.push(unary(UnOp::Not, OpTy::Bool, var(x)));
    for e in [
        int(0), int(-5), int(2147483647), int(-2147483648), int64(-9223372036854775808), int64(42), uint8(255), uint(4294967295),
        uint64(18446744073709551615), float(0.0), float(-0.0), float(1.0), float(0.1), float(-2.5), float(1e16), float(1.5e-7),
        float(0.0001), float(123456789.0), float(1e300), float(f64::NAN), float(f64::INFINITY), float(f64::NEG_INFINITY),
        bool(true), bool(false), unit(), string("q\"b\\n\n\r\t\u{1}\u{1f}\u{7f}é\u{2028}\u{2029}€😀"),
    ] {
        es.push(e);
    }
    // Interpolation of every kind of value, with template escapes.
    let arr = m.intern(Type::Array(INT));
    let cell = m.cell(INT);
    let _ = cell;
    es.push(Expr::Concat(vec![
        lit_part("`a` ${b} \\ $ \n\r\t\u{2}é"),
        value_part(var(x), INT),
        value_part(var(x), TypeId::INT64),
        value_part(var(x), TypeId::UINT8),
        value_part(var(x), TypeId::UINT),
        value_part(var(x), TypeId::UINT64),
        value_part(var(x), STRING),
        value_part(var(x), TypeId::FLOAT),
        value_part(var(x), BOOL),
        value_part(var(x), UNIT),
        value_part(var(x), TypeId::BYTES),
        value_part(var(x), arr),
        lit_part(""),
    ]));
    // `&&` whose right side needs statements, `if` as a value and as statements.
    let l1 = m.local("t", INT);
    es.push(bin(BinOp::Or, OpTy::Bool, var(x), let_(l1, var(y), bin(BinOp::Eq, OpTy::Int, var(l1), int(1)))));
    es.push(if_(var(x), int(1), int(2)));
    let l2 = m.local("t", INT);
    es.push(if_(bin(BinOp::Eq, OpTy::Int, var(x), int(0)), let_(l2, int(1), var(l2)), int(3)));
    m.define(ops_fn, vec![x, y], UNIT, Expr::Tuple(es));

    // Patterns.
    let pats_fn = m.declare("pats", false);
    let point = m.add_enum(EnumDef { name: "Point".into(), params: 0, variants: vec![VariantDef::named("Point", vec![("x", INT), ("__proto__", INT)])], error: false, external: false });
    let pt = CtorRef { enum_id: point, variant: 0 };
    let shape = m.add_enum(EnumDef {
        name: "Shape".into(),
        params: 0,
        variants: vec![VariantDef::positional("Circle", vec![TypeId::FLOAT]), VariantDef::unit("Empty")],
        error: false,
        external: false,
    });
    let circle = CtorRef { enum_id: shape, variant: 0 };
    let empty = CtorRef { enum_id: shape, variant: 1 };
    let v = m.local("v", TypeId::ANY);
    let a = m.local("a", INT);
    let b = m.local("b", INT);
    let r = m.local("r", INT);
    let rest = m.local("rest", TypeId::ANY);
    let w = m.local("w", INT);
    let res = m.local("res", INT);
    let matched = match_(
        var(v),
        vec![
            arm(Pat::Tuple(vec![Pat::Lit(Lit::Int(1)), Pat::Bind(a)]), var(a)),
            arm(Pat::Lit(Lit::String("s".into())), int(2)),
            arm(Pat::Lit(Lit::Unit), int(3)),
            arm(p_ctor(pt, vec![Pat::Bind(b), Pat::Lit(Lit::Int(0))]), field(var(v), pt, 1)),
            arm(p_ctor(circle, vec![Pat::Lit(Lit::Float(1.0))]), int(4)),
            arm(p_ctor(empty, vec![]), ctor(empty, vec![])),
            arm(p_list(vec![Pat::Bind(r), Pat::Wild], Some(Pat::Bind(rest))), var(r)),
            arm_if(p_list(vec![], None), bool(true), int(5)),
            arm(Pat::Bind(w), var(w)),
            arm(Pat::Wild, int(6)),
        ],
    );
    let in_tuple = match_(call(pats_fn, vec![int(1)]), vec![arm(Pat::Lit(Lit::Bool(true)), int(1))]);
    m.define(pats_fn, vec![v], INT, let_(res, matched, Expr::Tuple(vec![var(res), in_tuple, list_with_tail(INT, vec![int(1), call(pats_fn, vec![int(2)])], var(rest)), list_with_tail(INT, vec![], var(rest)), list(INT, vec![])])));

    // A loop that owns its array, and one that does not.
    let loop_fn = m.declare("fill", false);
    let n = m.local("n", INT);
    let arr_v = m.local("arr", arr);
    let i = m.local("i", INT);
    let arr2 = m.local("arr2", arr);
    let j = m.local("j", INT);
    let owned = Expr::Loop {
        vars: vec![arr_v, i],
        inits: vec![builtin_ty(Builtin::ArrayFromList, vec![INT], vec![list(INT, vec![])]), int(0)],
        body: Box::new(if_(
            bin(BinOp::Ge, OpTy::Int, var(i), builtin_ty(Builtin::ArraySize, vec![INT], vec![var(arr_v)])),
            var(arr_v),
            Expr::Recur(vec![
                builtin_ty(Builtin::ArraySet, vec![INT], vec![var(arr_v), var(i), builtin_ty(Builtin::ArrayGet, vec![INT], vec![var(arr_v), var(i)])]),
                bin(BinOp::Add, OpTy::Int, var(i), int(1)),
            ]),
        )),
    };
    let shared = Expr::Loop {
        vars: vec![arr2, j],
        inits: vec![var(arr_v), int(0)],
        body: Box::new(match_(
            var(j),
            vec![
                arm(Pat::Lit(Lit::Int(9)), var(arr2)),
                arm(Pat::Wild, Expr::Recur(vec![builtin_ty(Builtin::ArraySet, vec![INT], vec![var(arr2), var(j), call(loop_fn, vec![var(arr2)])]), int(1)])),
            ],
        )),
    };
    let _ = n;
    m.define(loop_fn, vec![n], arr, let_(arr_v, owned, Expr::Tuple(vec![shared, var(n)])));
    emit_module(&m, &import())
}

/// Names (reserved words, globals, monomorphized copies, other modules), constants, exports of
/// suspending functions, the launcher, a runtime import with a file name and the test entry.
fn program() -> (String, String, String) {
    let mut m = Module::new();
    let color = m.add_enum(EnumDef { name: "Color".into(), params: 0, variants: vec![VariantDef::unit("Red"), VariantDef::unit("class")], error: false, external: false });
    let _ = color;
    let names = ["class", "Math", "Color$Red", "Util.in_util", "List.map[Int, String]", "List.map$suspend1[Int]", "new[{}]", "_private", "main"];
    let mut fns = Vec::new();
    for name in names {
        let f = m.declare(name, name == "Util.in_util" || name == "main" || name == "_private");
        fns.push(f);
    }
    let limit = m.declare("LIMIT", false);
    m.functions[limit].constant = true;
    m.define(limit, vec![], INT, bin(BinOp::Mul, OpTy::Int, int(6), int(7)));
    for (k, &f) in fns.iter().enumerate() {
        if names[k] == "main" {
            continue;
        }
        m.define(f, vec![], INT, int(k as i32));
    }
    let worker = m.declare("worker", false);
    m.functions[worker].suspends = true;
    m.define(worker, vec![], INT, int(1));
    let main = fns[fns.len() - 1];
    m.functions[main].host_exports = vec![HostExport { target: "js".into(), interface: None, name: "run".into() }];
    let mut sum = call(limit, vec![]);
    for &f in &fns[..fns.len() - 1] {
        sum = bin(BinOp::Add, OpTy::Int, sum, call(f, vec![]));
    }
    m.define(main, vec![], INT, sum);
    let program = emit_program(&m, &Options { runtime: RuntimeMode::Import(Some("rt.mjs".into())) });
    let exporting = emit_module_exporting(&m, &Options { runtime: RuntimeMode::Import(None) }, &[worker, fns[0]]);
    let test_main = emit_test_main("./main.mjs", &[TestEntry { name: "adds \"one\"", export: "adds" }, TestEntry { name: "Util.new", export: "new\u{2028}" }]);
    (program, exporting, test_main)
}

fn main() {
    let dir = std::env::args().nth(1).expect("output directory");
    let (program, exporting, test_main) = program();
    let files: Vec<(&str, String)> = vec![
        ("effects.js", effects()),
        ("fibers.js", fibers()),
        ("errors.js", errors()),
        ("asserts.js", asserts()),
        ("builtins.js", builtins()),
        ("program.js", program),
        ("exporting.js", exporting),
        ("test_main.js", test_main),
    ];
    for (name, js) in files {
        std::fs::write(format!("{dir}/{name}"), js).unwrap();
    }
}
