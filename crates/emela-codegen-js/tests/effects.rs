//! Effects (spec chapter 8) and external functions (spec chapter 12). Builds IR by hand, emits JS
//! and runs it on node. Handlers are passed in the evidence table and called directly (spec 16.5).
//! The emitted JS is also snapshotted with insta.

use std::path::PathBuf;
use std::process::Command;

use emela_codegen_js::{Options, RUNTIME, RUNTIME_FILE, RuntimeMode, emit_module};
use emela_core::build::*;
use emela_core::*;

/// Checks that the hand-built IR is well typed (`emela_core::verify`).
fn assert_well_typed(m: &Module) {
    if let Err(errors) = verify(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("ill-typed IR:\n{}", lines.join("\n"));
    }
}

/// Calls `main` and prints its return value, or `defect: <message>` on a defect.
const HARNESS: &str = r#"import { main } from "./main.mjs";
try {
  process.stdout.write(String(main()) + "\n");
} catch (e) {
  if (e?.name !== "Defect") throw e;
  process.stdout.write("defect: " + e.message + "\n");
}
"#;

fn run(name: &str, m: Module) -> String {
    assert_well_typed(&m);
    let js = emit_module(
        &m,
        &Options {
            runtime: RuntimeMode::Import(None),
        },
    );
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("codegen-js-effects")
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
    insta::assert_snapshot!(name, js);
    String::from_utf8(out.stdout).unwrap()
}

fn int_op(op: BinOp, a: Expr, b: Expr) -> Expr {
    bin(op, OpTy::Int, a, b)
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

fn main_fn(m: &mut Module, ret: TypeId, body: Expr) {
    let main = m.declare("main", true);
    m.define(main, vec![], ret, body);
}

#[test]
fn handlers_are_passed_as_evidence() {
    let mut m = Module::new();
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
    let counter = m.add_effect(EffectDef::new(
        "Counter",
        vec![
            OpDef::new("add", vec![TypeId::INT], TypeId::INT),
            OpDef::new("boom", vec![], TypeId::INT).failing(),
        ],
    ));
    let max = external(
        &mut m,
        "js_max",
        "Math.max",
        vec![TypeId::INT, TypeId::INT],
        TypeId::INT,
    );

    // handler Doubler { add(n) = n * 2, boom() = fail Oops }
    let doubler = m.declare("Doubler", false);
    let n = m.local("n", TypeId::INT);
    let add_ty = m.fn_type(vec![TypeId::INT], TypeId::INT);
    let boom_ty = m.func(FnType {
        fails: true,
        ..FnType::pure(vec![], TypeId::INT)
    });
    let handler = Expr::Handler {
        name: "Doubler".into(),
        effect: counter,
        ops: vec![
            lambda(vec![n], add_ty, int_op(BinOp::Mul, var(n), int(2))),
            lambda(vec![], boom_ty, fail(ctor(oops, vec![]))),
        ],
    };
    let counter_ty = m.handler(counter);
    m.define(doubler, vec![], counter_ty, handler);

    // fn use_it(ev) = { counter <- Counter; counter.add(21) }
    let use_it = m.declare("use_it", false);
    let ev = m.local("ev", TypeId::EVIDENCE);
    let op = |h: Expr, op: usize, args: Vec<Expr>, fails: bool| Expr::Call {
        callee: Callee::Op {
            handler: Box::new(h),
            effect: counter,
            op,
            ty_args: Vec::new(),
        },
        args,
        fails,
        suspends: false,
    };
    m.define(
        use_it,
        vec![ev],
        TypeId::INT,
        op(
            Expr::Use {
                ctx: Box::new(var(ev)),
                effect: counter,
            },
            0,
            vec![int(21)],
            false,
        ),
    );

    // with Doubler { use_it() + (h.boom() escape { Oops -> 1 }) + js_max(1, 2) }
    let h = m.local("h", counter_ty);
    let ctx = m.local("ev", TypeId::EVIDENCE);
    let body = int_op(
        BinOp::Add,
        int_op(
            BinOp::Add,
            call(use_it, vec![var(ctx)]),
            escape(
                op(var(h), 1, vec![], true),
                vec![arm(p_ctor(oops, vec![]), int(1))],
            ),
        ),
        call(max, vec![int(1), int(2)]),
    );
    main_fn(
        &mut m,
        TypeId::INT,
        Expr::With {
            binds: vec![
                WithBind::new(h, call(doubler, vec![])),
                WithBind::new(
                    ctx,
                    Expr::Provide {
                        base: None,
                        bindings: vec![(counter, var(h))],
                    },
                ),
            ],
            body: Box::new(body),
        },
    );
    assert_eq!(run("evidence", m), "45\n");
}

/// The empty table is `null`, and a function that is given it extends it with its own handler.
#[test]
fn the_empty_evidence_table_is_null() {
    let mut m = Module::new();
    let counter = m.add_effect(EffectDef::new(
        "Counter",
        vec![OpDef::new("add", vec![TypeId::INT], TypeId::INT)],
    ));

    // fn doubled(ev) = with handler Counter { add(n) = n * 2 } { counter <- Counter; counter.add(21) }
    let doubled = m.declare("doubled", false);
    let outer = m.local("ev", TypeId::EVIDENCE);
    let counter_ty = m.handler(counter);
    let h = m.local("h", counter_ty);
    let inner = m.local("ev", TypeId::EVIDENCE);
    let n = m.local("n", TypeId::INT);
    let add_ty = m.fn_type(vec![TypeId::INT], TypeId::INT);
    let handler = Expr::Handler {
        name: "Doubler".into(),
        effect: counter,
        ops: vec![lambda(vec![n], add_ty, int_op(BinOp::Mul, var(n), int(2)))],
    };
    let add = Expr::Call {
        callee: Callee::Op {
            handler: Box::new(Expr::Use {
                ctx: Box::new(var(inner)),
                effect: counter,
            }),
            effect: counter,
            op: 0,
            ty_args: Vec::new(),
        },
        args: vec![int(21)],
        fails: false,
        suspends: false,
    };
    let table = Expr::Provide {
        base: Some(Box::new(var(outer))),
        bindings: vec![(counter, var(h))],
    };
    m.define(
        doubled,
        vec![outer],
        TypeId::INT,
        Expr::With {
            binds: vec![WithBind::new(h, handler), WithBind::new(inner, table)],
            body: Box::new(add),
        },
    );
    let empty = Expr::Provide {
        base: None,
        bindings: Vec::new(),
    };
    main_fn(&mut m, TypeId::INT, call(doubled, vec![empty]));
    assert_eq!(run("empty_evidence", m), "42\n");
}

#[test]
fn host_strings_are_well_formed() {
    // `String.fromCharCode(0xD800)` returns a lone surrogate (spec 12.5).
    let mut m = Module::new();
    let lone = external(
        &mut m,
        "lone",
        "String.fromCharCode",
        vec![TypeId::INT],
        TypeId::STRING,
    );
    main_fn(&mut m, TypeId::STRING, call(lone, vec![int(0xD800)]));
    assert_eq!(run("well_formed", m), "\u{FFFD}\n");
}

#[test]
fn host_exceptions_are_defects() {
    // `JSON.parse("{")` throws a SyntaxError (spec 12.5).
    let mut m = Module::new();
    let parse = external(
        &mut m,
        "parse",
        "JSON.parse",
        vec![TypeId::STRING],
        TypeId::INT,
    );
    main_fn(&mut m, TypeId::INT, call(parse, vec![string("{")]));
    let out = run("foreign_defect", m);
    assert!(out.starts_with("defect: SyntaxError: "), "{out}");
}
