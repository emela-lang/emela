use crate::build::*;
use crate::*;

/// `fn fact(n, acc) = if n == 0 then acc else fact(n - 1, acc * n)`
fn fact_module() -> (Module, FnId) {
    let mut m = Module::new();
    let fact = m.declare("fact", true);
    let n = m.local("n", TypeId::INT);
    let acc = m.local("acc", TypeId::INT);
    let body = if_(
        bin(BinOp::Eq, OpTy::Int, var(n), int(0)),
        var(acc),
        call(
            fact,
            vec![
                bin(BinOp::Sub, OpTy::Int, var(n), int(1)),
                bin(BinOp::Mul, OpTy::Int, var(acc), var(n)),
            ],
        ),
    );
    m.define(fact, vec![n, acc], TypeId::INT, body);
    (m, fact)
}

#[test]
fn loopify_rewrites_tail_self_call() {
    let (mut m, fact) = fact_module();
    assert!(tail::loopify_function(&mut m, fact));
    let f = &m.functions[fact];
    let Expr::Loop { vars, inits, body } = &f.body else {
        panic!("not a Loop: {:?}", f.body);
    };
    // Loop variables are fresh, distinct from the parameters, and start from the arguments.
    assert_eq!(vars.len(), 2);
    assert!(vars.iter().all(|v| !f.params.contains(v)));
    assert_eq!(inits, &vec![var(f.params[0]), var(f.params[1])]);
    // Occurrences of the parameters in the body become loop variables, and the tail call becomes
    // Recur.
    let Expr::If { cond, then, else_ } = &**body else {
        panic!()
    };
    assert_eq!(**cond, bin(BinOp::Eq, OpTy::Int, var(vars[0]), int(0)));
    assert_eq!(**then, var(vars[1]));
    assert_eq!(
        **else_,
        Expr::Recur(vec![
            bin(BinOp::Sub, OpTy::Int, var(vars[0]), int(1)),
            bin(BinOp::Mul, OpTy::Int, var(vars[1]), var(vars[0])),
        ])
    );
}

#[test]
fn loopify_does_not_rewrite_const_initializers() {
    let mut m = Module::new();
    let constant = m.declare("A", false);
    m.functions[constant].constant = true;
    m.define(constant, vec![], TypeId::INT, call(constant, vec![]));

    assert!(!tail::loopify_function(&mut m, constant));
    assert_eq!(m.functions[constant].body, call(constant, vec![]));
}

#[test]
fn loopify_leaves_non_tail_calls() {
    // fn sum(n) = if n == 0 then 0 else n + sum(n - 1)
    let mut m = Module::new();
    let sum = m.declare("sum", false);
    let n = m.local("n", TypeId::INT);
    let body = if_(
        bin(BinOp::Eq, OpTy::Int, var(n), int(0)),
        int(0),
        bin(
            BinOp::Add,
            OpTy::Int,
            var(n),
            call(sum, vec![bin(BinOp::Sub, OpTy::Int, var(n), int(1))]),
        ),
    );
    m.define(sum, vec![n], TypeId::INT, body.clone());
    tail::loopify(&mut m);
    assert_eq!(m.functions[sum].body, body);
}

#[test]
fn loopify_ignores_calls_inside_lambda_and_other_functions() {
    // fn f(n) = (fn() => f(n))()   a call inside a lambda is not in f's tail position
    // fn g(n) = f(n)               tail calls to other functions are out of scope
    let mut m = Module::new();
    let f = m.declare("f", false);
    let g = m.declare("g", false);
    let n = m.local("n", TypeId::INT);
    let n2 = m.local("n", TypeId::INT);
    let thunk = m.fn_type(vec![], TypeId::INT);
    let fb = call_value(lambda(vec![], thunk, call(f, vec![var(n)])), vec![]);
    m.define(f, vec![n], TypeId::INT, fb.clone());
    m.define(g, vec![n2], TypeId::INT, call(f, vec![var(n2)]));
    assert_eq!(verify(&m), Ok(()));
    tail::loopify(&mut m);
    assert_eq!(m.functions[f].body, fb);
    assert_eq!(m.functions[g].body, call(f, vec![var(n2)]));
}

#[test]
fn loopify_through_let_and_match() {
    // fn len(xs, acc) = let ys = xs; match ys { [] => acc, [_, ..rest] => len(rest, acc + 1) }
    let mut m = Module::new();
    let len = m.declare("len", false);
    let ints = m.list(TypeId::INT);
    let xs = m.local("xs", ints);
    let acc = m.local("acc", TypeId::INT);
    let ys = m.local("ys", ints);
    let rest = m.local("rest", ints);
    let body = let_(
        ys,
        var(xs),
        match_(
            var(ys),
            vec![
                arm(p_list(vec![], None), var(acc)),
                arm(
                    p_list(vec![Pat::Wild], Some(Pat::Bind(rest))),
                    call(
                        len,
                        vec![var(rest), bin(BinOp::Add, OpTy::Int, var(acc), int(1))],
                    ),
                ),
            ],
        ),
    );
    m.define(len, vec![xs, acc], TypeId::INT, body);
    assert!(tail::loopify_function(&mut m, len));
    let Expr::Loop { vars, body, .. } = &m.functions[len].body else {
        panic!()
    };
    let Expr::Let { value, body, .. } = &**body else {
        panic!()
    };
    assert_eq!(**value, var(vars[0]));
    let Expr::Match { arms, .. } = &**body else {
        panic!()
    };
    assert_eq!(
        arms[1].body,
        Expr::Recur(vec![
            var(rest),
            bin(BinOp::Add, OpTy::Int, var(vars[1]), int(1))
        ])
    );
}

/// `error Boom(Int)`
fn boom_error(m: &mut Module) -> CtorRef {
    let enum_id = m.add_enum(EnumDef {
        name: "Boom".to_owned(),
        params: 0,
        variants: vec![VariantDef::positional("Boom", vec![TypeId::INT])],
        error: true,
        external: false,
    });
    CtorRef {
        enum_id,
        variant: 0,
    }
}

/// The body of each arm of an `escape` in tail position is a tail position; its target and the
/// guards of its arms are not (`[fn.loop]`).
#[test]
fn loopify_through_escape_arms() {
    // error Boom(Int)
    // fn f(n) = f(1) escape {
    //   Boom(at) where f(at) > 0 -> f(at)
    //   Boom(_) -> f(2) escape { _ -> f(n) }
    //   _ -> 1 + f(3)
    // }
    let mut m = Module::new();
    let boom = boom_error(&mut m);
    let f = m.declare("f", true);
    let n = m.local("n", TypeId::INT);
    let at = m.local("at", TypeId::INT);
    let call_f = |arg: Expr| call_fails(f, vec![arg]);
    let program = |n: Local, tail_call: &dyn Fn(Local) -> Expr| {
        escape(
            call_f(int(1)),
            vec![
                arm_if(
                    p_ctor(boom, vec![Pat::Bind(at)]),
                    bin(BinOp::Gt, OpTy::Int, call_f(var(at)), int(0)),
                    tail_call(at),
                ),
                arm(
                    p_ctor(boom, vec![Pat::Wild]),
                    escape(call_f(int(2)), vec![arm(Pat::Wild, tail_call(n))]),
                ),
                arm(
                    Pat::Wild,
                    bin(BinOp::Add, OpTy::Int, int(1), call_f(int(3))),
                ),
            ],
        )
    };
    let body = program(n, &|l| call_f(var(l)));
    m.define(f, vec![n], TypeId::INT, body);
    assert_eq!(verify(&m), Ok(()));
    assert!(tail::loopify_function(&mut m, f));
    assert_eq!(verify(&m), Ok(()));
    let Expr::Loop { vars, body, .. } = &m.functions[f].body else {
        panic!()
    };
    assert_eq!(**body, program(vars[0], &|l| Expr::Recur(vec![var(l)])));
}

/// A function whose self calls are all in the target of an `escape` or in the guard of an arm is
/// not a loop.
#[test]
fn loopify_leaves_escape_targets_and_guards() {
    let mut m = Module::new();
    let boom = boom_error(&mut m);
    let f = m.declare("f", true);
    let n = m.local("n", TypeId::INT);
    let is_zero = bin(BinOp::Eq, OpTy::Int, call_fails(f, vec![int(0)]), int(0));
    let body = escape(
        call_fails(f, vec![var(n)]),
        vec![
            arm_if(p_ctor(boom, vec![Pat::Wild]), is_zero, int(0)),
            arm(Pat::Wild, int(1)),
        ],
    );
    m.define(f, vec![n], TypeId::INT, body.clone());
    assert_eq!(verify(&m), Ok(()));
    assert!(!tail::loopify_function(&mut m, f));
    assert_eq!(m.functions[f].body, body);
}

#[test]
fn named_args_in_positional_order_are_untouched() {
    let mut m = Module::new();
    let f = m.declare("f", false);
    let e = named::in_written_order(
        &mut m,
        vec![(0, int(1), TypeId::INT), (1, int(2), TypeId::INT)],
        |args| call(f, args),
    );
    assert_eq!(e, call(f, vec![int(1), int(2)]));
}

#[test]
fn named_args_keep_written_evaluation_order() {
    // f(b: g(), a: 1, c: h()) → let arg0 = g(); let arg1 = h(); f(1, arg0, arg1)
    let mut m = Module::new();
    let f = m.declare("f", false);
    let g = m.declare("g", false);
    let h_ty = m.func(FnType {
        params: vec![],
        ret: TypeId::INT,
        fails: false,
        suspends: false,
        ev: false,
        uses: false,
        sets: None,
    });
    let h = m.local("h", h_ty);
    let e = named::in_written_order(
        &mut m,
        vec![
            (1, call(g, vec![]), TypeId::INT),
            (0, int(1), TypeId::INT),
            (2, call_value(var(h), vec![]), TypeId::INT),
        ],
        |args| call(f, args),
    );
    let Expr::Let {
        var: a0,
        value: v0,
        body,
    } = e
    else {
        panic!()
    };
    assert_eq!(*v0, call(g, vec![]));
    let Expr::Let {
        var: a1,
        value: v1,
        body,
    } = *body
    else {
        panic!()
    };
    assert_eq!(*v1, call_value(var(h), vec![]));
    assert_eq!(*body, call(f, vec![int(1), var(a0), var(a1)]));
}

#[test]
fn loopify_through_short_circuit() {
    // fn all_pos(xs) = match xs { [] => true, [x, ..rest] => x > 0 && all_pos(rest) }
    // fn any_zero(xs) = match xs { [] => false, [x, ..rest] => x == 0 || any_zero(rest) }
    let mut m = Module::new();
    for (name, op) in [("all_pos", BinOp::And), ("any_zero", BinOp::Or)] {
        let f = m.declare(name, false);
        let ints = m.list(TypeId::INT);
        let xs = m.local("xs", ints);
        let x = m.local("x", TypeId::INT);
        let rest = m.local("rest", ints);
        let test = bin(BinOp::Gt, OpTy::Int, var(x), int(0));
        m.define(
            f,
            vec![xs],
            TypeId::BOOL,
            match_(
                var(xs),
                vec![
                    arm(p_list(vec![], None), bool(op == BinOp::And)),
                    arm(
                        p_list(vec![Pat::Bind(x)], Some(Pat::Bind(rest))),
                        bin(op, OpTy::Bool, test.clone(), call(f, vec![var(rest)])),
                    ),
                ],
            ),
        );
        assert!(tail::loopify_function(&mut m, f));
        let Expr::Loop { body, .. } = &m.functions[f].body else {
            panic!()
        };
        let Expr::Match { arms, .. } = &**body else {
            panic!()
        };
        let recur = Expr::Recur(vec![var(rest)]);
        let expected = if op == BinOp::And {
            if_(test, recur, bool(false))
        } else {
            if_(test, bool(true), recur)
        };
        assert_eq!(arms[1].body, expected);
    }
}

/// `fn go[A, B, {E}](n, a: A) = if n == 0 then a else if n == 1 then go[A, B, E](..) else
/// go[<args>](..)`, with the type arguments that `args` gives.
fn generic_go(args: impl Fn(&mut Module, [TypeId; 3]) -> Vec<TypeId>) -> (Module, FnId) {
    let mut m = Module::new();
    let go = m.declare("go", false);
    let (a_ty, b_ty, e_param) = (m.type_param(0), m.type_param(1), m.type_param(2));
    let e_ty = m.intern(Type::Set(SetSummary {
        params: vec![e_param],
        ..SetSummary::default()
    }));
    let own = vec![a_ty, b_ty, e_ty];
    let args = args(&mut m, [a_ty, b_ty, e_ty]);
    let n = m.local("n", TypeId::INT);
    let a = m.local("a", a_ty);
    let is = |k| bin(BinOp::Eq, OpTy::Int, var(n), int(k));
    let body = if_(
        is(0),
        var(a),
        if_(
            is(1),
            call_ty(go, own, vec![int(0), var(a)]),
            call_ty(go, args, vec![int(1), var(a)]),
        ),
    );
    m.define(go, vec![n, a], a_ty, body);
    m.functions[go].type_params = 3;
    m.functions[go].set_params = vec![2];
    (m, go)
}

#[test]
fn loopify_rewrites_calls_that_pass_the_type_parameters_on() {
    let (mut m, go) = generic_go(|_, own| own.to_vec());
    assert!(tail::loopify_function(&mut m, go));
    assert!(matches!(m.functions[go].body, Expr::Loop { .. }));
}

/// Another instantiation is not a next iteration, whether a type, the order of the parameters or a
/// set differs. The call of the function for the same one stays too: it becomes a loop once
/// monomorphization has made a function of each instantiation.
#[test]
fn loopify_leaves_calls_for_another_instantiation() {
    type Args = fn(&mut Module, [TypeId; 3]) -> Vec<TypeId>;
    let cases: [(&str, Args); 5] = [
        ("a known type", |_, [_, b, e]| vec![TypeId::INT, b, e]),
        ("a larger type", |m, [a, b, e]| vec![m.list(a), b, e]),
        ("another order", |_, [a, b, e]| vec![b, a, e]),
        ("a known set", |m, [a, b, _]| {
            vec![a, b, m.intern(Type::Set(SetSummary::default()))]
        }),
        ("a larger set", |m, [a, b, _]| {
            let larger = SetSummary {
                fails: true,
                params: vec![m.type_param(2)],
                ..SetSummary::default()
            };
            vec![a, b, m.intern(Type::Set(larger))]
        }),
    ];
    for (name, args) in cases {
        let (mut m, go) = generic_go(args);
        let before = m.functions[go].body.clone();
        assert!(!tail::loopify_function(&mut m, go), "{name}");
        tail::loopify(&mut m);
        assert_eq!(m.functions[go].body, before, "{name}");
    }
}

/// Types that differ only in sets have a joined one, wherever in them the sets are. Whether a call
/// of a function value may fail is more than that: it decides how the value is called.
#[test]
fn sets_in_types_are_joined() {
    let mut types = TypeTable::default();
    let mut set = |fails, ev| {
        types.intern(Type::Set(SetSummary {
            fails,
            ev,
            ..SetSummary::default()
        }))
    };
    let (none, error, effect) = (set(false, false), set(true, false), set(false, true));
    let both = set(true, true);
    let mut func = |fails, uses| {
        types.func(FnType {
            fails,
            uses,
            ..FnType::pure(Vec::new(), TypeId::INT)
        })
    };
    let (plain, using, failing) = (func(false, false), func(false, true), func(true, false));
    let some_enum = EnumId::from_raw(0.into());
    for (a, b, joined) in [
        (none, error, Some(error)),
        (error, effect, Some(both)),
        (plain, using, Some(using)),
        (plain, failing, None),
        (plain, TypeId::INT, None),
    ] {
        assert_eq!(types.join_sets(a, b), joined);
        assert_eq!(types.join_sets(b, a), joined);
        let mut inside = |t| {
            [
                types.list(t),
                types.tuple(vec![TypeId::INT, t]),
                types.enum_type(some_enum, vec![t]),
                types.func(FnType::pure(vec![t], t)),
            ]
        };
        let (a, b, joined) = (inside(a), inside(b), joined.map(inside));
        for i in 0..a.len() {
            assert_eq!(types.join_sets(a[i], b[i]), joined.map(|t| t[i]));
        }
    }
    let (pair, triple) = (
        types.tuple(vec![none; 2]),
        types.tuple(vec![none, none, none]),
    );
    assert_eq!(types.join_sets(pair, triple), None);
}

fn prelude_cons() -> (emela_types::TyCons, crate::SigCons) {
    use emela_types::{TyConData, TyConKind, TyCons, TyParam};
    let mut cons = TyCons::new();
    let option = cons.alloc(TyConData {
        name: "Option".into(),
        kind: TyConKind::Enum,
        params: vec![TyParam::new("A")],
    });
    let bytes = cons.alloc(TyConData {
        name: "Bytes".into(),
        kind: TyConKind::Type,
        params: Vec::new(),
    });
    let array = cons.alloc(TyConData {
        name: "Array".into(),
        kind: TyConKind::Type,
        params: vec![TyParam::new("A")],
    });
    (
        cons,
        crate::SigCons {
            option,
            bytes,
            array,
        },
    )
}

#[test]
fn builtin_names_are_unique_and_found_by_lookup() {
    for &op in Builtin::ALL {
        let i = op.info();
        assert_eq!(Builtin::lookup(i.module, i.name), Some(op), "{}", i.path());
        assert_eq!(i.pure, op != Builtin::Dbg, "{}", i.path());
    }
    assert_eq!(
        Builtin::lookup(Some("String"), "length"),
        Some(Builtin::StringLength)
    );
    assert_eq!(Builtin::lookup(None, "dbg"), Some(Builtin::Dbg));
    assert_eq!(Builtin::lookup(None, "inspect"), Some(Builtin::Inspect));
    // Prelude functions are not qualified.
    assert_eq!(Builtin::lookup(Some("Prelude"), "panic"), None);
    assert_eq!(Builtin::lookup(Some("List"), "map"), None);
}

#[test]
fn builtin_schemes() {
    let (cons, sig_cons) = prelude_cons();
    let show = |op: Builtin| format!("{}", op.info().scheme(sig_cons).display(&cons));
    assert_eq!(show(Builtin::StringLength), "fn(String) -> Int");
    assert_eq!(
        show(Builtin::StringSplit),
        "fn(String, String) -> List[String]"
    );
    assert_eq!(
        show(Builtin::StringJoin),
        "fn(List[String], String) -> String"
    );
    assert_eq!(show(Builtin::IntCheckedAdd), "fn(Int, Int) -> Option[Int]");
    assert_eq!(show(Builtin::FloatRound), "fn(Float) -> Int");
    assert_eq!(show(Builtin::Panic), "fn(String) -> Never");
    assert_eq!(show(Builtin::Todo), "fn() -> Never");
    assert_eq!(show(Builtin::Dbg), "∀ A. fn(A) -> A");
    assert_eq!(Builtin::Dbg.info().path(), "dbg");
    assert_eq!(show(Builtin::Inspect), "∀ A. fn(A) -> String");
    assert_eq!(Builtin::Int64FromInt.info().path(), "Int64.from_int");
    assert_eq!(show(Builtin::BytesSize), "fn(Bytes) -> Int");
    assert_eq!(show(Builtin::ArrayFromList), "∀ A. fn(List[A]) -> Array[A]");
    assert_eq!(show(Builtin::ArrayFill), "∀ A. fn(A, Int) -> Array[A]");
    assert_eq!(
        show(Builtin::ArraySet),
        "∀ A. fn(Array[A], Int, A) -> Array[A]"
    );
    assert_eq!(
        show(Builtin::ArrayConcat),
        "∀ A. fn(List[Array[A]]) -> Array[A]"
    );
    assert_eq!(Builtin::ArrayGet.info().path(), "Std.Array.get");
}

#[test]
fn option_enum_is_shared() {
    let mut m = Module::new();
    let a = m.option_enum();
    let b = m.option_enum();
    assert_eq!(a, b);
    assert_eq!(m.enums.len(), 1);
    assert_eq!(m.some_ctor().variant, OPTION_SOME);
    let none = m.none_ctor();
    assert_eq!(m.variant(none).name, "None");
    let a0 = m.type_param(0);
    assert_eq!(m.enums[a].variants[OPTION_SOME].tys, vec![a0]);
}

#[test]
fn type_subst_replaces_params() {
    let mut m = Module::new();
    let opt = m.option_enum();
    let a = m.type_param(0);
    let opt_a = m.enum_type(opt, vec![a]);
    let t = m.list(opt_a);
    let pair = m.tuple(vec![TypeId::INT, TypeId::STRING]);
    let opt_pair = m.enum_type(opt, vec![pair]);
    let expected = m.list(opt_pair);
    assert_eq!(m.types.subst(t, &[pair]), expected);
    // A type without parameters is returned as is, and equal types are one ID.
    assert_eq!(m.types.subst(pair, &[TypeId::BOOL]), pair);
    assert_eq!(m.tuple(vec![TypeId::INT, TypeId::STRING]), pair);
    assert!(m.types.has_param(t));
    assert!(!m.types.has_param(expected));
}

#[test]
fn types_are_interned() {
    let mut m = Module::new();
    assert_eq!(m.intern(Type::Int), TypeId::INT);
    assert_eq!(m.intern(Type::Any), TypeId::ANY);
    assert_eq!(m.ty(TypeId::EVIDENCE), &Type::Evidence);
    let f = FnType {
        params: vec![TypeId::INT],
        ret: TypeId::BOOL,
        fails: false,
        suspends: false,
        ev: false,
        uses: false,
        sets: None,
    };
    let a = m.func(f.clone());
    let b = m.func(f.clone());
    assert_eq!(a, b);
    let c = m.func(FnType { fails: true, ..f });
    assert_ne!(a, c);
    let n = m.types.len();
    m.list(a);
    m.list(b);
    assert_eq!(m.types.len(), n + 1);
}

/// `fn id[A](x: A) -> A { x }`.
fn id_fn(m: &mut Module) -> FnId {
    let id = m.declare("id", false);
    let a = m.type_param(0);
    let x = m.local("x", a);
    m.define(id, vec![x], a, var(x));
    m.functions[id].type_params = 1;
    id
}

#[test]
fn type_of_follows_type_arguments() {
    let mut m = Module::new();
    let id = id_fn(&mut m);
    let none = m.none_ctor();
    let some = m.some_ctor();
    let opt_int = m.enum_type(none.enum_id, vec![TypeId::INT]);
    let ints = m.list(TypeId::INT);
    // A function used as a value takes the evidence table (`Typer::fn_value`).
    let id_str = m.func(FnType {
        ev: true,
        ..FnType::pure(vec![TypeId::STRING], TypeId::STRING)
    });
    let exprs = [
        (call_ty(id, vec![TypeId::INT], vec![int(1)]), TypeId::INT),
        (fn_ref_ty(id, vec![TypeId::STRING]), id_str),
        (ctor_ty(none, vec![TypeId::INT], vec![]), opt_int),
        (ctor_ty(some, vec![TypeId::INT], vec![int(1)]), opt_int),
        (list(TypeId::INT, vec![]), ints),
        // The first branch that is not `Never` decides.
        (if_(bool(true), fail(unit()), string("s")), TypeId::STRING),
        (builtin(Builtin::IntParse, vec![string("1")]), opt_int),
        (builtin(Builtin::Todo, vec![]), TypeId::NEVER),
    ];
    let mut t = Typer::new(&m);
    for (e, ty) in &exprs {
        assert_eq!(t.type_of(e), *ty, "{e:?}");
    }
}

#[test]
fn type_of_remembers_let_chains() {
    // let x0 = 0; let x1 = 1; ...; "end"
    let mut m = Module::new();
    let xs: Vec<Local> = (0..2000).map(|_| m.local("x", TypeId::INT)).collect();
    let chain = xs
        .iter()
        .enumerate()
        .rev()
        .fold(string("end"), |body, (i, &x)| let_(x, int(i as i32), body));
    let mut t = Typer::new(&m);
    // Asking at every node walks the chain once.
    let mut e = &chain;
    while let Expr::Let { value, body, .. } = e {
        assert_eq!(t.type_of(e), TypeId::STRING);
        assert_eq!(t.type_of(value), TypeId::INT);
        e = body;
    }
}

#[test]
fn verify_accepts_well_typed_ir() {
    let mut m = Module::new();
    let id = id_fn(&mut m);
    let main = m.declare("main", true);
    let none = m.none_ctor();
    let opt_int = m.enum_type(none.enum_id, vec![TypeId::INT]);
    // A function used as a value takes the evidence table (`Typer::fn_value`).
    let id_str = m.func(FnType {
        ev: true,
        ..FnType::pure(vec![TypeId::STRING], TypeId::STRING)
    });
    let (a, b, c) = (
        m.local("a", TypeId::INT),
        m.local("b", id_str),
        m.local("c", opt_int),
    );
    let body = let_(
        a,
        call_ty(id, vec![TypeId::INT], vec![int(1)]),
        let_(
            b,
            fn_ref_ty(id, vec![TypeId::STRING]),
            let_(
                c,
                ctor_ty(none, vec![TypeId::INT], vec![]),
                call_value(var(b), vec![string("s"), unit()]),
            ),
        ),
    );
    m.define(main, vec![], TypeId::STRING, body);
    assert_eq!(verify(&m), Ok(()));
}

#[test]
fn verify_reports_every_ill_typed_place() {
    let mut m = Module::new();
    let id = id_fn(&mut m);
    let main = m.declare("main", true);
    let some = m.some_ctor();
    let ints = m.list(TypeId::INT);
    let int_fn = m.fn_type(vec![], TypeId::INT);
    let (a, b) = (m.local("a", TypeId::INT), m.local("b", ints));
    let body = let_(
        a,
        // An argument of the wrong type, then a missing type argument.
        call_ty(id, vec![TypeId::INT], vec![string("s")]),
        let_(
            b,
            list(TypeId::INT, vec![call(id, vec![int(1)])]),
            tuple(vec![
                ctor_ty(some, vec![TypeId::INT], vec![string("s")]),
                if_(bool(true), int(1), string("s")),
                lambda(vec![], int_fn, string("s")),
                Expr::Recur(vec![]),
            ]),
        ),
    );
    m.define(main, vec![], TypeId::UNIT, body);
    let errors: Vec<String> = verify(&m)
        .unwrap_err()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        errors,
        [
            "main: let a%1 > arg 0: value: expected Int, found String",
            // Without type arguments, `A` is left as is.
            "main: let b%2 > elem 0: 0 type arguments for id with 1",
            "main: let b%2 > elem 0 > arg 0: value: expected A, found Int",
            "main: let b%2 > elem 0: value: expected Int, found A",
            "main: elem 0 > arg 0: value: expected Int, found String",
            "main: elem 1: branches of types Int and String",
            "main: elem 2 > lambda: body: expected Int, found String",
            "main: elem 3: recur outside a loop",
            "main: body: expected (), found (Option[Int], Int, fn() -> Int, Never)",
        ]
    );
}

/// The arguments of every kind of call, and the fields of a constructor pattern, are checked by
/// position: one that is missing, one too many and one of the wrong type.
#[test]
fn verify_checks_arguments_and_fields_by_position() {
    let mut m = Module::new();
    let id = id_fn(&mut m);
    let a = m.type_param(0);
    let pair = m.add_enum(EnumDef {
        name: "Pair".to_owned(),
        params: 1,
        variants: vec![VariantDef::positional("Pair", vec![a, TypeId::INT])],
        error: false,
        external: false,
    });
    let pair_ctor = CtorRef {
        enum_id: pair,
        variant: 0,
    };
    let int_pair = m.enum_type(pair, vec![TypeId::INT]);
    let string_pair = m.enum_type(pair, vec![TypeId::STRING]);
    let option = m.option_enum();
    let opt_int = m.enum_type(option, vec![TypeId::INT]);
    // The evidence table is the last parameter.
    let int_to_string = m.func(FnType {
        ev: true,
        ..FnType::pure(vec![TypeId::INT], TypeId::STRING)
    });
    let get = OpDef::new("get", vec![TypeId::INT], TypeId::BOOL);
    let effect = m.add_effect(EffectDef::new("E", vec![get]));
    let handler = m.handler(effect);
    let (f, h, p, i, x) = (
        m.local("f", int_to_string),
        m.local("h", handler),
        m.local("p", int_pair),
        m.local("i", TypeId::INT),
        m.local("x", TypeId::STRING),
    );
    let one = || int(1);
    let s = || string("s");
    let recur = |args| Expr::Loop {
        vars: vec![i],
        inits: vec![one()],
        body: Box::new(if_(bool(true), var(i), Expr::Recur(args))),
    };
    let matched = |fields| match_(var(p), vec![arm(p_ctor(pair_ctor, fields), unit())]);
    let cases = [
        (
            "call, too few",
            TypeId::INT,
            call_ty(id, vec![TypeId::INT], vec![]),
        ),
        (
            "call, too many",
            TypeId::INT,
            call_ty(id, vec![TypeId::INT], vec![one(), s()]),
        ),
        (
            "value, too few",
            TypeId::STRING,
            call_value(var(f), vec![one()]),
        ),
        (
            "value, wrong",
            TypeId::STRING,
            call_value(var(f), vec![s(), one()]),
        ),
        (
            "operation, too few",
            TypeId::BOOL,
            call_op(var(h), effect, 0, vec![], false, false),
        ),
        (
            "operation, wrong",
            TypeId::BOOL,
            call_op(var(h), effect, 0, vec![s()], false, false),
        ),
        (
            "cell, wrong",
            TypeId::UNIT,
            builtin_ty(Builtin::CellSet, vec![TypeId::INT], vec![s(), s()]),
        ),
        (
            "builtin, too many",
            opt_int,
            builtin(Builtin::IntParse, vec![one(), one()]),
        ),
        (
            "ctor, too few",
            string_pair,
            ctor_ty(pair_ctor, vec![TypeId::STRING], vec![one()]),
        ),
        ("recur, wrong", TypeId::INT, recur(vec![s()])),
        ("recur, too few", TypeId::INT, recur(vec![])),
        (
            "pattern, wrong",
            TypeId::UNIT,
            matched(vec![Pat::Bind(x), Pat::Bind(x)]),
        ),
        (
            "pattern, too many",
            TypeId::UNIT,
            matched(vec![Pat::Wild, Pat::Wild, Pat::Bind(x)]),
        ),
    ];
    for (name, ret, body) in cases {
        let case = m.declare(name, false);
        m.define(case, vec![], ret, body);
    }
    let errors: Vec<String> = verify(&m)
        .unwrap_err()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        errors,
        [
            "call, too few: 0 arguments for 1 parameters",
            "call, too many: 2 arguments for 1 parameters",
            "value, too few: 1 arguments for 2 parameters",
            "value, wrong: arg 0: value: expected Int, found String",
            "value, wrong: arg 1: value: expected evidence, found Int",
            "operation, too few: 0 arguments for 1 parameters",
            "operation, wrong: arg 0: value: expected Int, found String",
            "cell, wrong: arg 0: value: expected cell Int, found String",
            "cell, wrong: arg 1: value: expected Int, found String",
            "builtin, too many: 2 arguments for 1 parameters",
            "builtin, too many: arg 0: value: expected String, found Int",
            "ctor, too few: 1 arguments for 2 parameters",
            "ctor, too few: arg 0: value: expected String, found Int",
            "recur, wrong: loop > else > recur > arg 0: value: expected Int, found String",
            "recur, too few: loop > else > recur: 0 arguments for 1 parameters",
            "pattern, wrong: arm 0: binding: expected String, found Int",
            "pattern, wrong: arm 0: binding: expected String, found Int",
            "pattern, too many: arm 0: 3 field patterns for 2 fields",
        ]
    );
}

/// Operation calls, handler implementations and evidence bindings are checked against `OpDef`s
/// and what each `EffectDef` instantiates.
#[test]
fn verify_checks_operations() {
    let mut m = Module::new();
    let e = m.add_effect(EffectDef::new(
        "E",
        vec![
            OpDef::new("get", vec![TypeId::INT], TypeId::STRING),
            OpDef::suspend("wait", vec![], TypeId::INT),
        ],
    ));
    // `G[Int]`, `G[$f.0]` (the key in a generic `f`) and an unrelated `H`.
    let a = m.type_param(0);
    let generic = |m: &mut Module, name: &str, decl: &str, args: Vec<TypeId>| {
        let ret = args.first().copied().unwrap_or(TypeId::UNIT);
        m.add_effect(EffectDef {
            name: name.to_owned(),
            decl: decl.to_owned(),
            args,
            ops: vec![OpDef::new("get", vec![], ret)],
            label_of: None,
            display: None,
        })
    };
    let g_int = generic(&mut m, "G[Int]", "G", vec![TypeId::INT]);
    let g_a = generic(&mut m, "G[$f.0]", "G", vec![a]);
    let h = generic(&mut m, "H", "H", vec![]);
    let main = m.declare("main", true);
    let str_fn = m.fn_type(vec![TypeId::STRING], TypeId::STRING);
    let unit_fn = m.fn_type(vec![], TypeId::UNIT);
    let int_fn = m.fn_type(vec![], TypeId::INT);
    let e_ty = m.handler(e);
    let (x, hv, r) = (
        m.local("x", TypeId::STRING),
        m.local("h", e_ty),
        m.local("r", TypeId::INT),
    );
    let handler = |effect, ops| Expr::Handler {
        name: "X".into(),
        effect,
        ops,
    };
    let body = let_(
        hv,
        // `get` takes an Int, and `wait` returns one.
        handler(
            e,
            vec![
                lambda(vec![x], str_fn, var(x)),
                lambda(vec![], unit_fn, unit()),
            ],
        ),
        let_(
            r,
            call_op(var(hv), e, 0, vec![string("s")], false, false),
            Expr::Provide {
                base: None,
                bindings: vec![
                    (g_a, handler(g_int, vec![lambda(vec![], int_fn, int(1))])),
                    (g_int, handler(h, vec![lambda(vec![], unit_fn, unit())])),
                ],
            },
        ),
    );
    m.define(main, vec![], TypeId::EVIDENCE, body);
    let errors: Vec<String> = verify(&m)
        .unwrap_err()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        errors,
        [
            "main: let h%1 > op 0: parameter: expected String, found Int",
            "main: let h%1 > op 1: result: expected Int, found ()",
            "main: let r%2 > arg 0: value: expected Int, found String",
            "main: let r%2: value: expected Int, found String",
            "main: binding 1: expected handler G[Int], found handler H",
        ]
    );
}

fn tuple(es: Vec<Expr>) -> Expr {
    Expr::Tuple(es)
}
