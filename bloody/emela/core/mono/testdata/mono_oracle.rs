//! Monomorphizes hand-built modules with the Rust implementation and prints the result, for
//! `mono_tests.blood` to compare against.
//!
//! Built as the `src/main.rs` of a binary crate outside the workspace, with
//! `emela-core = { path = "<checkout>/crates/emela-core" }` at the reference commit (`cc709495`);
//! its output is `mono_oracle.txt`.

use emela_core::build::*;
use emela_core::*;

fn names(m: &Module, fs: &[FnId]) -> String {
    let ns: Vec<String> = fs.iter().map(|&f| m.functions[f].name.clone()).collect();
    ns.join(", ")
}

fn verified(m: &Module) -> String {
    match verify_monomorphic(m) {
        Ok(()) => "ok".to_owned(),
        Err(es) => es.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "),
    }
}

fn report(name: &str, input: &Module, roots: &[FnId]) {
    let out = monomorphize_traced(input, roots);
    println!("== {name}");
    print!("{}", dump(&out.module));
    println!("roots: {}", names(&out.module, &out.roots));
    println!("origins:");
    for (f, &o) in out.origins.iter() {
        println!("  {} <- {}", out.module.functions[f].name, input.functions[o].name);
    }
    for (a, b) in &out.missing_impls {
        println!("missing: {a} for {b}");
    }
    let mut displays: Vec<(EnumId, ErrorDisplay)> =
        out.module.error_display.iter().map(|(&k, &v)| (k, v)).collect();
    displays.sort_by_key(|(k, _)| k.into_raw().into_u32());
    for (id, d) in displays {
        let shown = match d {
            ErrorDisplay::Structure => "structure".to_owned(),
            ErrorDisplay::Impl(f) => out.module.functions[f].name.clone(),
        };
        println!("error display: {} by {shown}", out.module.enums[id].name);
    }
    println!("verify: {}", verified(&out.module));
}

fn report_from(name: &str, input: &Module, roots: &[FnId]) {
    let (out, rs) = monomorphize_from(input, roots);
    println!("== {name}");
    print!("{}", dump(&out));
    let rs: Vec<String> = rs
        .iter()
        .map(|r| match r {
            Some(f) => out.functions[*f].name.clone(),
            None => "-".to_owned(),
        })
        .collect();
    println!("roots: {}", rs.join(", "));
    println!("verify: {}", verified(&out));
}

/// `id[A](x: A) -> A`, called at Int and at String from `main`.
fn generic() -> (Module, Vec<FnId>) {
    let mut m = Module::new();
    let a = m.type_param(0);
    let id = m.declare("id", false);
    let x = m.local("x", a);
    m.define(id, vec![x], a, var(x));
    m.functions[id].type_params = 1;
    let main = m.declare("main", true);
    let r1 = m.local("r1", TypeId::INT);
    let r2 = m.local("r2", TypeId::STRING);
    let body = let_(
        r1,
        call_ty(id, vec![TypeId::INT], vec![int(1)]),
        let_(r2, call_ty(id, vec![TypeId::STRING], vec![string("s")]), unit()),
    );
    m.define(main, vec![], TypeId::UNIT, body);
    (m, vec![main])
}

/// A trait with an impl for `Point`, a generic impl for `Box[A]` and a default method, called
/// for both and for `Int`, which has no impl.
fn traits() -> (Module, Vec<FnId>) {
    let mut m = Module::new();
    let a = m.type_param(0);
    let point = m.add_enum(EnumDef {
        name: "Point".into(),
        params: 0,
        variants: vec![VariantDef::positional("Point", vec![TypeId::INT])],
        error: false,
        external: false,
    });
    let boxed = m.add_enum(EnumDef {
        name: "Box".into(),
        params: 1,
        variants: vec![VariantDef::positional("Box", vec![a])],
        error: false,
        external: false,
    });
    let point_ty = m.enum_type(point, vec![]);
    let box_a = m.enum_type(boxed, vec![a]);
    let box_point = m.enum_type(boxed, vec![point_ty]);
    let pc = CtorRef { enum_id: point, variant: 0 };
    let bc = CtorRef { enum_id: boxed, variant: 0 };
    let size = m.declare("Size.size", false);
    let s = m.local("self", a);
    m.define(size, vec![s], TypeId::INT, int(0));
    m.functions[size].type_params = 1;
    let double = m.declare("Size.double", false);
    let d = m.local("self", a);
    m.define(double, vec![d], TypeId::INT, bin(BinOp::Mul, OpTy::Int, call_ty(size, vec![a], vec![var(d)]), int(2)));
    m.functions[double].type_params = 1;
    let point_size = m.declare("Point: Size.size", false);
    let p = m.local("self", point_ty);
    m.define(point_size, vec![p], TypeId::INT, field(var(p), pc, 0));
    let box_size = m.declare("Box: Size.size", false);
    let b = m.local("self", box_a);
    m.define(box_size, vec![b], TypeId::INT, call_ty(size, vec![a], vec![field(var(b), bc, 0)]));
    m.functions[box_size].type_params = 1;
    m.dispatch.insert(size, Dispatch { impls: vec![(point_ty, point_size), (box_a, box_size)], ..Dispatch::default() });
    m.dispatch.insert(double, Dispatch { default: true, ..Dispatch::default() });
    let main = m.declare("main", true);
    let pv = m.local("p", point_ty);
    let n1 = m.local("n1", TypeId::INT);
    let bx = m.local("bx", box_point);
    let n2 = m.local("n2", TypeId::INT);
    let n3 = m.local("n3", TypeId::INT);
    let body = let_(
        pv,
        ctor(pc, vec![int(3)]),
        let_(
            n1,
            call_ty(double, vec![point_ty], vec![var(pv)]),
            let_(
                bx,
                ctor_ty(bc, vec![point_ty], vec![var(pv)]),
                let_(
                    n2,
                    call_ty(size, vec![box_point], vec![var(bx)]),
                    let_(n3, call_ty(size, vec![TypeId::INT], vec![int(1)]), unit()),
                ),
            ),
        ),
    );
    m.define(main, vec![], TypeId::UNIT, body);
    (m, vec![main])
}

/// Derived Eq, Ord and Show of enums, one of which has a field whose Show is written, with `==`,
/// interpolation, `dbg` and an assert on them.
fn derived() -> (Module, Vec<FnId>) {
    let mut m = Module::new();
    let a = m.type_param(0);
    let ordering = m.add_enum(EnumDef {
        name: "Ordering".into(),
        params: 0,
        variants: vec![VariantDef::unit("Less"), VariantDef::unit("Equal"), VariantDef::unit("Greater")],
        error: false,
        external: false,
    });
    let ordering_ty = m.enum_type(ordering, vec![]);
    let color = m.add_enum(EnumDef {
        name: "Color".into(),
        params: 0,
        variants: vec![VariantDef::unit("Red"), VariantDef::positional("Rgb", vec![TypeId::INT, TypeId::STRING])],
        error: false,
        external: false,
    });
    let dur = m.add_enum(EnumDef {
        name: "Dur".into(),
        params: 0,
        variants: vec![VariantDef::positional("Dur", vec![TypeId::INT])],
        error: false,
        external: false,
    });
    let dur_ty = m.enum_type(dur, vec![]);
    let list_dur = m.list(dur_ty);
    let shape = m.add_enum(EnumDef {
        name: "Shape".into(),
        params: 0,
        variants: vec![VariantDef::named("Sq", vec![("side", TypeId::INT), ("d", dur_ty)]), VariantDef::unit("Dot")],
        error: false,
        external: false,
    });
    let plain = m.add_enum(EnumDef {
        name: "Plain".into(),
        params: 0,
        variants: vec![VariantDef::positional("Plain", vec![dur_ty, list_dur])],
        error: false,
        external: false,
    });
    let oops = m.add_enum(EnumDef {
        name: "Oops".into(),
        params: 0,
        variants: vec![VariantDef::named("Oops", vec![("d", dur_ty)])],
        error: true,
        external: false,
    });
    let color_ty = m.enum_type(color, vec![]);
    let shape_ty = m.enum_type(shape, vec![]);
    let plain_ty = m.enum_type(plain, vec![]);
    let oops_ty = m.enum_type(oops, vec![]);
    let eq = m.declare("Eq.eq", false);
    let e1 = m.local("self", a);
    let e2 = m.local("other", a);
    m.define(eq, vec![e1, e2], TypeId::BOOL, bool(false));
    m.functions[eq].type_params = 1;
    let cmp = m.declare("Ord.compare", false);
    let c1 = m.local("self", a);
    let c2 = m.local("other", a);
    m.define(cmp, vec![c1, c2], ordering_ty, ctor(CtorRef { enum_id: ordering, variant: 1 }, vec![]));
    m.functions[cmp].type_params = 1;
    let show = m.declare("Show.show", false);
    let s1 = m.local("self", a);
    m.define(show, vec![s1], TypeId::STRING, string(""));
    m.functions[show].type_params = 1;
    let dur_show = m.declare("Dur: Show.show", false);
    let ds = m.local("self", dur_ty);
    m.define(dur_show, vec![ds], TypeId::STRING, string("d"));
    m.traits = PreludeTraits { eq: Some(eq), compare: Some(cmp), show: Some(show) };
    m.dispatch.insert(eq, Dispatch { derived: Some(Derived { op: DeriveOp::Eq, enums: vec![color, shape, dur] }), ..Dispatch::default() });
    m.dispatch.insert(cmp, Dispatch { derived: Some(Derived { op: DeriveOp::Compare, enums: vec![color, shape, dur] }), ..Dispatch::default() });
    m.dispatch.insert(show, Dispatch { impls: vec![(dur_ty, dur_show)], derived: Some(Derived { op: DeriveOp::Show, enums: vec![color, shape] }), ..Dispatch::default() });
    m.trait_impls = vec![TraitImpls {
        builtin: Some(DeriveOp::Show),
        impls: vec![(dur_ty, vec![]), (color_ty, vec![]), (shape_ty, vec![]), (oops_ty, vec![])],
    }];
    m.show_trait = Some(0);
    let main = m.declare("main", true);
    let c = m.local("c", color_ty);
    let sh = m.local("s", shape_ty);
    let pl = m.local("p", plain_ty);
    let b1 = m.local("b1", TypeId::BOOL);
    let b2 = m.local("b2", TypeId::BOOL);
    let t1 = m.local("t1", TypeId::STRING);
    let t2 = m.local("t2", TypeId::STRING);
    let o1 = m.local("o1", ordering_ty);
    let x1 = m.local("x1", shape_ty);
    let x2 = m.local("x2", plain_ty);
    let u1 = m.local("u1", TypeId::UNIT);
    let sq = CtorRef { enum_id: shape, variant: 0 };
    let dc = CtorRef { enum_id: dur, variant: 0 };
    let pc = CtorRef { enum_id: plain, variant: 0 };
    let assert = Expr::Assert(Box::new(Assert {
        cond: AssertCond::Compare { op: BinOp::Eq, op_ty: OpTy::Structural, ty: shape_ty, lhs: var(sh), rhs: var(sh) },
        text: "s == s".into(),
        location: Some("main.emel:9:3".into()),
    }));
    let body = let_(c, ctor(CtorRef { enum_id: color, variant: 1 }, vec![int(1), string("x")]),
        let_(sh, ctor(sq, vec![int(2), ctor(dc, vec![int(5)])]),
        let_(pl, ctor(pc, vec![ctor(dc, vec![int(6)]), list(dur_ty, vec![])]),
        let_(b1, call_ty(eq, vec![color_ty], vec![var(c), var(c)]),
        let_(b2, bin(BinOp::Ne, OpTy::Structural, var(sh), var(sh)),
        let_(t1, Expr::Concat(vec![lit_part("s="), value_part(var(sh), shape_ty), lit_part(" c="), value_part(var(c), color_ty)]),
        let_(t2, call_ty(show, vec![color_ty], vec![var(c)]),
        let_(o1, call_ty(cmp, vec![shape_ty], vec![var(sh), var(sh)]),
        let_(x1, builtin_ty(Builtin::Dbg, vec![shape_ty], vec![var(sh)]),
        let_(x2, builtin_ty(Builtin::Dbg, vec![plain_ty], vec![var(pl)]),
        let_(u1, assert, unit())))))))))));
    m.define(main, vec![], TypeId::UNIT, body);
    let thrower = m.declare("thrower", true);
    m.define(thrower, vec![], TypeId::UNIT, fail(ctor(CtorRef { enum_id: oops, variant: 0 }, vec![ctor(dc, vec![int(7)])])));
    m.functions[thrower].fails = true;
    (m, vec![main, thrower])
}

/// A function generic in a set type parameter that takes the evidence table, called with a set
/// that needs no table and with one that does, and a function used as a value.
fn evidence() -> (Module, Vec<FnId>) {
    let mut m = Module::new();
    let p0 = m.type_param(0);
    let set = m.intern(Type::Set(SetSummary { fails: false, suspends: false, ev: false, params: vec![p0] }));
    let work = m.declare("work", false);
    let x = m.local("x", TypeId::INT);
    let ev = m.local("ev", TypeId::EVIDENCE);
    m.define(work, vec![x, ev], TypeId::INT, var(x));
    m.functions[work].type_params = 1;
    m.functions[work].set_params = vec![0];
    m.functions[work].fails = true;
    m.functions[work].sets = Some(FnSets { errors: set, effects: set });
    let helper = m.declare("helper", false);
    let y = m.local("y", TypeId::INT);
    m.define(helper, vec![y], TypeId::INT, var(y));
    let empty = m.intern(Type::Set(SetSummary::default()));
    let full = m.intern(Type::Set(SetSummary { fails: true, suspends: false, ev: true, params: vec![] }));
    let fty = m.func(FnType { params: vec![TypeId::INT], ret: TypeId::INT, fails: false, suspends: false, ev: true, uses: false, sets: None });
    let main = m.declare("main", true);
    let r1 = m.local("r1", TypeId::INT);
    let r2 = m.local("r2", TypeId::INT);
    let h = m.local("h", fty);
    let table = || Expr::Provide { base: None, bindings: vec![] };
    let body = let_(r1, call_ty(work, vec![empty], vec![int(1), table()]),
        let_(r2, call_ty(work, vec![full], vec![int(2), table()]),
        let_(h, fn_ref(helper), unit())));
    m.define(main, vec![], TypeId::UNIT, body);
    (m, vec![main])
}

/// A generic enum with a capability field (`type Held[T](cell: use Cell[T])`).
fn capability() -> (Module, Vec<FnId>) {
    let mut m = Module::new();
    let a = m.type_param(0);
    let cell_a = m.add_effect(EffectDef {
        name: "Cell[$Held.0]".into(),
        decl: "Cell".into(),
        args: vec![a],
        ops: vec![OpDef::new("get", vec![], a)],
        label_of: None,
        display: None,
    });
    let cell_int = m.add_effect(EffectDef {
        name: "Cell[Int]".into(),
        decl: "Cell".into(),
        args: vec![TypeId::INT],
        ops: vec![OpDef::new("get", vec![], TypeId::INT)],
        label_of: None,
        display: None,
    });
    let h_a = m.handler(cell_a);
    let held = m.add_enum(EnumDef {
        name: "Held".into(),
        params: 1,
        variants: vec![VariantDef::positional("Held", vec![h_a])],
        error: false,
        external: false,
    });
    let h_int = m.handler(cell_int);
    let held_int = m.enum_type(held, vec![TypeId::INT]);
    let hold = m.declare("hold", true);
    let c = m.local("c", h_int);
    m.define(hold, vec![c], held_int, ctor_ty(CtorRef { enum_id: held, variant: 0 }, vec![TypeId::INT], vec![var(c)]));
    let peek = m.declare("peek", true);
    let hv = m.local("h", held_int);
    let body = call_op(field(var(hv), CtorRef { enum_id: held, variant: 0 }, 0), cell_int, 0, vec![], false, false);
    m.define(peek, vec![hv], TypeId::INT, body);
    (m, vec![hold, peek])
}

/// Generic roots: one taking an argument (exported, with host names) and one taking none.
fn roots() -> (Module, Vec<FnId>) {
    let mut m = Module::new();
    let a = m.type_param(0);
    let idx = m.declare("idx", true);
    let x = m.local("x", a);
    m.define(idx, vec![x], a, var(x));
    m.functions[idx].type_params = 1;
    m.functions[idx].host_exports = vec![HostExport { target: "js".into(), interface: None, name: "idx".into() }];
    let t = m.declare("t", true);
    let v = m.local("v", a);
    m.define(t, vec![], TypeId::UNIT, let_(v, builtin_ty(Builtin::Panic, vec![], vec![string("no")]), unit()));
    m.functions[t].type_params = 1;
    (m, vec![idx, t])
}

fn main() {
    let (m, r) = generic();
    report("generic", &m, &r);
    let (m, r) = traits();
    report("traits", &m, &r);
    let (m, r) = derived();
    report("derived", &m, &r);
    let (m, r) = evidence();
    report("evidence", &m, &r);
    let (m, r) = capability();
    report("capability", &m, &r);
    let (m, r) = roots();
    report("roots traced", &m, &r);
    report_from("roots from", &m, &r);
}
