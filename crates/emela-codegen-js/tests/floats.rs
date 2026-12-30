//! Which Float variables of a loop start as `+x`, so that the engine holds them as numbers. Builds
//! IR by hand, emits JS and looks at the line that declares the loop's variables.

use emela_codegen_js::{Options, RuntimeMode, emit_module};
use emela_core::build::*;
use emela_core::*;

/// `fn go(i: Int, x: Float, y: Float) -> R = loop { if i == 0 then done else next }`, where a
/// test gives `done` and `next`.
struct Loop {
    m: Module,
    go: FnId,
    i: Local,
    x: Local,
    y: Local,
}

impl Loop {
    fn new() -> Loop {
        let mut m = Module::new();
        let go = m.declare("go", true);
        let i = m.local("i", TypeId::INT);
        let x = m.local("x", TypeId::FLOAT);
        let y = m.local("y", TypeId::FLOAT);
        Loop { m, go, i, x, y }
    }

    /// `go(i - 1, x, y)`.
    fn next(&self, x: Expr, y: Expr) -> Expr {
        let i = bin(BinOp::Sub, OpTy::Int, var(self.i), int(1));
        call(self.go, vec![i, x, y])
    }

    /// The variables among `x` and `y` that start as `+x` when the loop ends with `done` and goes
    /// on with `next`.
    fn held(mut self, ret: TypeId, done: Expr, next: Expr) -> Vec<&'static str> {
        let end = bin(BinOp::Eq, OpTy::Int, var(self.i), int(0));
        let params = vec![self.i, self.x, self.y];
        self.m.define(self.go, params, ret, if_(end, done, next));
        let start = loop_start(self.m);
        ["x", "y"]
            .into_iter()
            .filter(|name| start.contains(&format!("= +{name}$")))
            .collect()
    }
}

/// The line of the emitted JS that gives the variables of the first loop their first values.
fn loop_start(mut m: Module) -> String {
    tail::loopify(&mut m);
    if let Err(errors) = verify(&m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("ill-typed IR:\n{}", lines.join("\n"));
    }
    let runtime = RuntimeMode::Import(None);
    let js = emit_module(&m, &Options { runtime });
    js.lines()
        .map(str::trim)
        .find(|line| line.starts_with("let "))
        .unwrap_or_else(|| panic!("no loop in:\n{js}"))
        .to_owned()
}

fn float_op(op: BinOp, a: Expr, b: Expr) -> Expr {
    bin(op, OpTy::Float, a, b)
}

/// A function on Floats that the loop calls.
fn callee(m: &mut Module) -> FnId {
    let f = m.declare("f", false);
    let a = m.local("a", TypeId::FLOAT);
    m.define(f, vec![a], TypeId::FLOAT, var(a));
    f
}

#[test]
fn operands_and_copies_are_numbers() {
    // go(i - 1, x * y + -y, if x < y { y } else { x })
    let l = Loop::new();
    let sum = float_op(
        BinOp::Add,
        float_op(BinOp::Mul, var(l.x), var(l.y)),
        unary(UnOp::Neg, OpTy::Float, var(l.y)),
    );
    let larger = if_(float_op(BinOp::Lt, var(l.x), var(l.y)), var(l.y), var(l.x));
    let (done, next) = (var(l.x), l.next(sum, larger));
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["x", "y"]);
}

/// In a Fibonacci step the copy to the first slot should stay numeric
/// when both slots are used only in arithmetic.
#[test]
fn copying_a_float_to_an_arithmetic_operand_keeps_it_numeric() {
    let l = Loop::new();
    let sum = float_op(BinOp::Add, var(l.x), var(l.y));
    let (done, next) = (var(l.x), l.next(var(l.y), sum));
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["x", "y"]);
}

#[test]
fn an_argument_of_a_call_is_an_object() {
    // go(i - 1, f(x), y + 1.0)
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let y = float_op(BinOp::Add, var(l.y), float(1.0));
    let (done, next) = (var(l.x), l.next(call(f, vec![var(l.x)]), y));
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);
}

#[test]
fn a_field_is_an_object() {
    // match (x, i) { (a, _) => go(i - 1, a, y) }
    let mut l = Loop::new();
    let a = l.m.local("a", TypeId::FLOAT);
    let next = match_(
        Expr::Tuple(vec![var(l.x), var(l.i)]),
        vec![arm(
            Pat::Tuple(vec![Pat::Bind(a), Pat::Wild]),
            l.next(var(a), var(l.y)),
        )],
    );
    let done = var(l.x);
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);
}

#[test]
fn a_captured_variable_is_an_object() {
    // let g = fn() => x + 1.0; go(i - 1, g(), y)
    let mut l = Loop::new();
    let thunk = l.m.fn_type(vec![], TypeId::FLOAT);
    let g = l.m.local("g", thunk);
    let next = let_(
        g,
        lambda(vec![], thunk, float_op(BinOp::Add, var(l.x), float(1.0))),
        l.next(call_value(var(g), vec![]), var(l.y)),
    );
    let done = var(l.x);
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);
}

#[test]
fn a_copy_for_an_object_is_an_object() {
    // go(i - 1, y, f(x) + y): the next iteration hands `y` to `f`, as `x`.
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let y = float_op(BinOp::Add, call(f, vec![var(l.x)]), var(l.y));
    let (done, next) = (var(l.x), l.next(var(l.y), y));
    assert!(l.held(TypeId::FLOAT, done, next).is_empty());
}

/// The answer for one variable decides about the next one: `x` is passed on for `y`, `y` for `z`.
#[test]
fn copies_are_followed_to_the_last_one() {
    // fn go(i: Int, x: Float, y: Float, z: Float) -> Float =
    //   if i == 0 then x else go(i - 1, f(z), x, y)
    let mut m = Module::new();
    let f = callee(&mut m);
    let go = m.declare("go", true);
    let i = m.local("i", TypeId::INT);
    let [x, y, z] = ["x", "y", "z"].map(|name| m.local(name, TypeId::FLOAT));
    let less = bin(BinOp::Sub, OpTy::Int, var(i), int(1));
    let body = if_(
        bin(BinOp::Eq, OpTy::Int, var(i), int(0)),
        var(x),
        call(go, vec![less, call(f, vec![var(z)]), var(x), var(y)]),
    );
    m.define(go, vec![i, x, y, z], TypeId::FLOAT, body);
    let start = loop_start(m);
    assert!(!start.contains('+'), "{start}");
}

#[test]
fn a_let_passes_a_float_on() {
    // let z = if x < y { y } else { x }; go(i - 1, z, y)
    let mut l = Loop::new();
    let z = l.m.local("z", TypeId::FLOAT);
    let larger = if_(float_op(BinOp::Lt, var(l.x), var(l.y)), var(l.y), var(l.x));
    let next = let_(z, larger, l.next(var(z), var(l.y)));
    let done = var(l.x);
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["x", "y"]);

    // let z = x; go(i - 1, f(z), y): `z` is an object, so `x` is.
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let z = l.m.local("z", TypeId::FLOAT);
    let next = let_(z, var(l.x), l.next(call(f, vec![var(z)]), var(l.y)));
    let done = var(l.x);
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);

    // go(i - 1, { let z = x; z + 1.0 }, { let w = y; f(w) })
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let [z, w] = ["z", "w"].map(|name| l.m.local(name, TypeId::FLOAT));
    let x = let_(z, var(l.x), float_op(BinOp::Add, var(z), float(1.0)));
    let y = let_(w, var(l.y), call(f, vec![var(w)]));
    let (done, next) = (var(l.x), l.next(x, y));
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["x"]);
}

/// A call counts wherever it is in what the iteration evaluates.
#[test]
fn every_part_of_a_value_counts() {
    type Shape = fn(&mut Module, Expr) -> Expr;
    let shapes: [(&str, Shape); 4] = [
        // let z = e; z
        ("the value of a let", |m, e| {
            let z = m.local("z", TypeId::FLOAT);
            let_(z, e, var(z))
        }),
        // if e < 1.0 { 1.0 } else { 2.0 }
        ("a condition", |_, e| {
            if_(float_op(BinOp::Lt, e, float(1.0)), float(1.0), float(2.0))
        }),
        // e match { _ -> 1.0 }
        ("what a match takes", |_, e| {
            match_(e, vec![arm(Pat::Wild, float(1.0))])
        }),
        // 0 match { _ if e < 1.0 -> 1.0; _ -> 2.0 }
        ("a guard", |_, e| {
            let test = float_op(BinOp::Lt, e, float(1.0));
            let arms = vec![
                arm_if(Pat::Wild, test, float(1.0)),
                arm(Pat::Wild, float(2.0)),
            ];
            match_(int(0), arms)
        }),
    ];
    for (name, shape) in shapes {
        // go(i - 1, shape(f(x)), y)
        let mut l = Loop::new();
        let f = callee(&mut l.m);
        let e = call(f, vec![var(l.x)]);
        let e = shape(&mut l.m, e);
        let (done, next) = (var(l.x), l.next(e, var(l.y)));
        assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"], "{name}");
    }
}

#[test]
fn a_condition_counts() {
    // if f(x) < y { go(i - 1, x, y) } else { x }
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let test = float_op(BinOp::Lt, call(f, vec![var(l.x)]), var(l.y));
    let next = if_(test, l.next(var(l.x), var(l.y)), var(l.x));
    let done = var(l.x);
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);

    // i match { _ if f(y) < x -> go(i - 1, x, y); _ -> x }
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let test = float_op(BinOp::Lt, call(f, vec![var(l.y)]), var(l.x));
    let next = match_(
        var(l.i),
        vec![
            arm_if(Pat::Wild, test, l.next(var(l.x), var(l.y))),
            arm(Pat::Wild, var(l.x)),
        ],
    );
    let done = var(l.x);
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["x"]);
}

#[test]
fn what_ends_the_loop_does_not_count() {
    // if i == 0 {
    //   let z = f(x); if f(y) < z { (z, y) } else { (x, y) match { p if f(x) < z -> p; p -> p } }
    // } else { go(i - 1, x + y, y) }
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let pair = l.m.tuple(vec![TypeId::FLOAT, TypeId::FLOAT]);
    let z = l.m.local("z", TypeId::FLOAT);
    let [p, q] = ["p", "q"].map(|name| l.m.local(name, pair));
    let done = let_(
        z,
        call(f, vec![var(l.x)]),
        if_(
            float_op(BinOp::Lt, call(f, vec![var(l.y)]), var(z)),
            Expr::Tuple(vec![var(z), var(l.y)]),
            match_(
                Expr::Tuple(vec![var(l.x), var(l.y)]),
                vec![
                    arm_if(
                        Pat::Bind(p),
                        float_op(BinOp::Lt, call(f, vec![var(l.x)]), var(z)),
                        var(p),
                    ),
                    arm(Pat::Bind(q), var(q)),
                ],
            ),
        ),
    );
    let next = l.next(float_op(BinOp::Add, var(l.x), var(l.y)), var(l.y));
    assert_eq!(l.held(pair, done, next), ["x", "y"]);
}

#[test]
fn an_iteration_that_suspends_needs_objects() {
    // let s = f(1.0); go(i - 1, x + s, y), where `f` may suspend.
    let mut l = Loop::new();
    let f = l.m.declare("f", false);
    let a = l.m.local("a", TypeId::FLOAT);
    l.m.define(f, vec![a], TypeId::FLOAT, var(a));
    l.m.functions[f].suspends = true;
    l.m.functions[l.go].suspends = true;
    let s = l.m.local("s", TypeId::FLOAT);
    let next = let_(
        s,
        call_suspends(f, vec![float(1.0)]),
        l.next(float_op(BinOp::Add, var(l.x), var(s)), var(l.y)),
    );
    let done = var(l.x);
    assert!(l.held(TypeId::FLOAT, done, next).is_empty());

    // let _ = stop(); go(i - 1, x + y, y)
    let mut l = Loop::new();
    l.m.functions[l.go].suspends = true;
    let unit = l.m.local("_", TypeId::UNIT);
    let next = let_(
        unit,
        fiber(FiberOp::Kernel(KernelOp::Stop), vec![]),
        l.next(float_op(BinOp::Add, var(l.x), var(l.y)), var(l.y)),
    );
    let done = var(l.x);
    assert!(l.held(TypeId::FLOAT, done, next).is_empty());
}

/// `loop (var, k) = (init, 0) { if k == 3 then var else recur(next, k + 1) }`.
fn inner(m: &mut Module, var_: Local, init: Expr, next: Expr) -> Expr {
    let k = m.local("k", TypeId::INT);
    Expr::Loop {
        vars: vec![var_, k],
        inits: vec![init, int(0)],
        body: Box::new(if_(
            bin(BinOp::Eq, OpTy::Int, var(k), int(3)),
            var(var_),
            Expr::Recur(vec![next, bin(BinOp::Add, OpTy::Int, var(k), int(1))]),
        )),
    }
}

#[test]
fn what_an_inner_loop_starts_with_follows_its_variable() {
    // go(i - 1, loop (s, k) = (x, 0) { … recur(s + 1.0, k + 1) }, y): `s` is a number, so `x` is.
    let mut l = Loop::new();
    let s = l.m.local("s", TypeId::FLOAT);
    let next = float_op(BinOp::Add, var(s), float(1.0));
    let x = inner(&mut l.m, s, var(l.x), next);
    let (done, next) = (var(l.x), l.next(x, var(l.y)));
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["x", "y"]);

    // The same with recur(f(s), k + 1): `s` is an object, so `x` is.
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let s = l.m.local("s", TypeId::FLOAT);
    let x = inner(&mut l.m, s, var(l.x), call(f, vec![var(s)]));
    let (done, next) = (var(l.x), l.next(x, var(l.y)));
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);
}

#[test]
fn what_an_inner_loop_does_counts() {
    // go(i - 1, x + 1.0, loop (s, k) = (0.0, 0) { … recur(f(x) + s, k + 1) })
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let s = l.m.local("s", TypeId::FLOAT);
    let sum = float_op(BinOp::Add, call(f, vec![var(l.x)]), var(s));
    let y = inner(&mut l.m, s, float(0.0), sum);
    let x = float_op(BinOp::Add, var(l.x), float(1.0));
    let (done, next) = (var(l.x), l.next(x, y));
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);
}

#[test]
fn every_way_to_the_next_iteration_counts() {
    // if x < y { go(i - 1, x, y) } else { go(i - 1, f(x), y) }
    let mut l = Loop::new();
    let f = callee(&mut l.m);
    let next = if_(
        float_op(BinOp::Lt, var(l.x), var(l.y)),
        l.next(var(l.x), var(l.y)),
        l.next(call(f, vec![var(l.x)]), var(l.y)),
    );
    let done = var(l.x);
    assert_eq!(l.held(TypeId::FLOAT, done, next), ["y"]);
}

/// A plus would turn any other value into a number.
#[test]
fn only_a_float_gets_a_plus() {
    // fn go(name: String, n: Int, x: Float) -> String =
    //   if x < 1.0 then name else go(name, n, x - 1.0)
    let mut m = Module::new();
    let go = m.declare("go", true);
    let name = m.local("name", TypeId::STRING);
    let n = m.local("n", TypeId::INT);
    let x = m.local("x", TypeId::FLOAT);
    let less = float_op(BinOp::Sub, var(x), float(1.0));
    let body = if_(
        float_op(BinOp::Lt, var(x), float(1.0)),
        var(name),
        call(go, vec![var(name), var(n), less]),
    );
    m.define(go, vec![name, n, x], TypeId::STRING, body);
    assert_eq!(loop_start(m), "let $t0 = name$0, $t1 = n$1, $t2 = +x$2;");
}

#[test]
fn a_number_needs_no_plus() {
    // loop (x, k) = (0.5, 0) { … }
    let mut m = Module::new();
    let go = m.declare("go", true);
    let x = m.local("x", TypeId::FLOAT);
    let next = float_op(BinOp::Add, var(x), float(1.0));
    let body = inner(&mut m, x, float(0.5), next);
    m.define(go, vec![], TypeId::FLOAT, body);
    assert_eq!(loop_start(m), "let $t0 = 0.5, $t1 = 0;");
}
