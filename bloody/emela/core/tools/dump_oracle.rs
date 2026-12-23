use emela_core::build::*;
use emela_core::*;

fn main() {
    let mut m = Module::new();
    let opt = m.option_enum();
    let a = m.type_param(0);
    let shape = m.add_enum(EnumDef {
        name: "Shapes.Shape".into(),
        params: 0,
        variants: vec![
            VariantDef::positional("Circle", vec![TypeId::FLOAT]),
            VariantDef::named("Rect", vec![("width", TypeId::FLOAT), ("height", TypeId::FLOAT)]),
            VariantDef::unit("Dot"),
        ],
        error: false,
        external: false,
    });
    let err = m.add_enum(EnumDef { name: "E.Oops".into(), params: 0, variants: vec![VariantDef::named("Oops", vec![("code", TypeId::INT)])], error: true, external: true });
    let eff = m.add_effect(EffectDef::new("Log", vec![OpDef::new("info", vec![TypeId::STRING], TypeId::UNIT), OpDef::suspend("wait", vec![a], a).failing()]));
    let _eff2 = m.add_effect(EffectDef { name: "St[$f.0]".into(), decl: "St".into(), args: vec![a], ops: vec![OpDef { type_params: 2, ..OpDef::new("get", vec![], a) }], label_of: None, display: None });
    let ext = m.declare("ext", false);
    let s = m.local("s", TypeId::STRING);
    m.define_external(ext, vec![s], TypeId::UNIT, External { bindings: vec![
        ExternalBinding { target: "js".into(), host: HostRef::Global("console.log".into()) },
        ExternalBinding { target: "wasm".into(), host: HostRef::Import { module: HostModule::Bundled("std/x.mjs".into()), name: "f\"q".into() } },
        ExternalBinding { target: "c".into(), host: HostRef::Import { module: HostModule::File("/a/b.c".into()), name: "g".into() } },
        ExternalBinding { target: "n".into(), host: HostRef::Import { module: HostModule::Named("env".into()), name: "sin".into() } },
    ]});
    let main = m.declare("main", true);
    let x = m.local("x", TypeId::INT);
    let xs = m.local("xs", Type::List(TypeId::INT));
    let ints = m.list(TypeId::INT);
    let sets = m.intern(Type::Set(SetSummary { fails: true, suspends: false, ev: true, params: vec![a] }));
    let none_set = m.intern(Type::Set(SetSummary::default()));
    let fty = m.func(FnType { params: vec![TypeId::INT, a], ret: TypeId::BOOL, fails: true, suspends: true, ev: true, uses: true, sets: Some(FnSets { errors: sets, effects: none_set }) });
    let f = m.local("f", fty);
    let l = m.local("lam", TypeId::INT);
    let lam_ty = m.func(FnType { params: vec![TypeId::INT], ret: TypeId::INT, fails: true, suspends: true, ev: false, uses: false, sets: None });
    let y = m.local("y", TypeId::INT);
    let rest = m.local("rest", ints);
    let h = m.local("h", Type::Handler(eff));
    let tup = m.tuple(vec![TypeId::INT, TypeId::STRING]);
    let cellt = m.cell(TypeId::INT);
    let t = m.local("t", tup);
    let c = m.local("c", cellt);
    let fs = m.local("fs", TypeId::FIBER_SCOPE);
    let arr = m.intern(Type::Array(TypeId::BYTES));
    let w = m.local("w", arr);
    let ev = m.local("ev", TypeId::EVIDENCE);
    let some = m.some_ctor();
    let rect = CtorRef { enum_id: shape, variant: 1 };
    let body = let_(x, bin(BinOp::Add, OpTy::Int, int(1), int(-2)), let_(xs, list_with_tail(TypeId::INT, vec![var(x), int(3)], list(TypeId::INT, vec![])),
        let_(l, call_value_fails(lambda(vec![y], lam_ty, unary(UnOp::Neg, OpTy::Int, var(y))), vec![int(4)]),
        let_(t, Expr::Tuple(vec![int64(-5), string("tab\t\"q\" é \u{1F600} \u{7}")]),
        let_(c, builtin_ty(Builtin::CellNew, vec![TypeId::INT], vec![uint8(255)]),
        let_(w, Expr::Lit(Lit::Float(1.5e-7)),
        let_(h, Expr::Handler { name: "H".into(), effect: eff, ops: vec![unit(), unit()] },
        let_(ev, Expr::Provide { base: Some(Box::new(var(ev))), bindings: vec![(eff, var(h))] },
        Expr::Tuple(vec![
            match_(var(xs), vec![
                arm(p_list(vec![Pat::Bind(y)], Some(Pat::Bind(rest))), var(y)),
                arm_if(p_list(vec![], None), bool(true), int(0)),
                arm(Pat::Tuple(vec![Pat::Lit(Lit::Int(1)), Pat::Wild]), int(1)),
                arm(p_ctor(rect, vec![Pat::Lit(Lit::Float(2.0)), Pat::Wild]), int(2)),
                arm(p_ctor(some, vec![Pat::Lit(Lit::String("s".into()))]), int(2)),
            ]),
            field(ctor(rect, vec![float(1.0), float(1e16)]), rect, 1),
            field(var(f), rect, 7),
            ctor_ty(some, vec![TypeId::INT], vec![uint(7)]),
            ctor_ty(m.none_ctor(), vec![TypeId::INT], vec![]),
            if_(bool(false), escape(fail(ctor(CtorRef { enum_id: err, variant: 0 }, vec![int(1)])), vec![arm(Pat::Wild, uint64(9))]), Expr::Recur(vec![int(1)])),
            Expr::Loop { vars: vec![y], inits: vec![int(0)], body: Box::new(Expr::Concat(vec![lit_part("a\n"), value_part(var(y), TypeId::INT)])) },
            Assert::compare(BinOp::Le, OpTy::Int, TypeId::INT, var(x), int(1), "x <= 1"),
            Assert::at(Assert::bool(bool(true), "true"), Some("a.emel:1:2".into())),
            Expr::Assert(Box::new(Assert { cond: AssertCond::Shown { cond: bool(true), op: BinOp::Ne, ty: TypeId::INT, lhs: var(x), rhs: var(y) }, text: "q".into(), location: None })),
            call_op(var(h), eff, 1, vec![int(1)], true, true),
            Expr::Use { ctx: Box::new(var(ev)), effect: eff },
            Expr::With { binds: vec![WithBind::managed(h, unit(), "H", unit()), WithBind::cleanup(c, unit(), "C", let_(y, int(1), var(y))), WithBind::new(fs, unit())], body: Box::new(var(x)) },
            fiber(FiberOp::Scope { fails: true, background: true }, vec![var(f)]),
            fiber(FiberOp::Attempt { exit: shape, suspends: false }, vec![var(f)]),
            fiber(FiberOp::CauseKind { kind: err }, vec![var(f)]),
            fiber(FiberOp::Join, vec![var(f)]),
            call_ty(main, vec![tup, cellt, fty], vec![fn_ref_ty(ext, vec![arr])]),
            Expr::Lambda { params: vec![], ty: TypeId::INT, body: Box::new(unit()), suspends: true },
            Expr::Lit(Lit::Float(f64::NAN)), Expr::Lit(Lit::Float(-0.0)), Expr::Lit(Lit::Float(1e300)), Expr::Lit(Lit::Float(0.1)), Expr::Lit(Lit::Float(f64::INFINITY)),
            Expr::Lit(Lit::Bool(false)),
            bin(BinOp::Or, OpTy::Structural, var(x), var(x)),
        ])))))))));
    m.define(main, vec![f], TypeId::UNIT, body);
    m.functions[main].type_params = 3;
    m.functions[main].fails = true;
    m.functions[main].suspends = true;
    let k = m.declare("k", false);
    m.functions[k].constant = true;
    m.define(k, vec![], ints, list(TypeId::INT, vec![]));
    let _ = opt;
    print!("{}", dump(&m));
    eprintln!("verify: {:?}", verify(&m).err().map(|v| v.iter().map(|e| e.to_string()).collect::<Vec<_>>()));
}
