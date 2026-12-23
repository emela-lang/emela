use emela_core::build::*;
use emela_core::*;
use emela_core::opt::{CoreFns, Options, Rules};

fn module() -> Module {
    let mut m = Module::new();
    // fn add(a, b) = a + b
    let add = m.declare("add", false);
    let a = m.local("a", TypeId::INT);
    let b = m.local("b", TypeId::INT);
    m.define(add, vec![a, b], TypeId::INT, bin(BinOp::Add, OpTy::Int, var(a), var(b)));
    // fn sq(x) = let y = x; y * y
    let sq = m.declare("sq", false);
    let x = m.local("x", TypeId::INT);
    let y = m.local("y", TypeId::INT);
    m.define(sq, vec![x], TypeId::INT, let_(y, var(x), bin(BinOp::Mul, OpTy::Int, var(y), var(y))));
    // fn sum(n, acc) = if n == 0 then acc else sum(n - 1, add(acc, n))
    let sum = m.declare("sum", false);
    let n = m.local("n", TypeId::INT);
    let acc = m.local("acc", TypeId::INT);
    m.define(sum, vec![n, acc], TypeId::INT, if_(bin(BinOp::Eq, OpTy::Int, var(n), int(0)), var(acc),
        call(sum, vec![bin(BinOp::Sub, OpTy::Int, var(n), int(1)), call(add, vec![var(acc), var(n)])])));
    // export fn main(k) = let f = |z| sq(z) + 1; let c = 2 * 3; let o = Some(c); match o { Some(v) -> f(v) + add(k, 0) ; None -> sum(k, 0) }
    let main = m.declare("main", true);
    let k = m.local("k", TypeId::INT);
    let z = m.local("z", TypeId::INT);
    let fty = m.fn_type(vec![TypeId::INT], TypeId::INT);
    let f = m.local("f", fty);
    let c = m.local("c", TypeId::INT);
    let some = m.some_ctor();
    let none = m.none_ctor();
    let opt_int = m.enum_type(some.enum_id, vec![TypeId::INT]);
    let o = m.local("o", opt_int);
    let v = m.local("v", TypeId::INT);
    let body = let_(f, lambda(vec![z], fty, bin(BinOp::Add, OpTy::Int, call(sq, vec![var(z)]), int(1))),
        let_(c, bin(BinOp::Mul, OpTy::Int, int(2), int(3)),
        let_(o, ctor_ty(some, vec![TypeId::INT], vec![var(c)]),
        match_(var(o), vec![
            arm(p_ctor(some, vec![Pat::Bind(v)]), bin(BinOp::Add, OpTy::Int, call_value(var(f), vec![var(v)]), call(add, vec![var(k), int(0)]))),
            arm(p_ctor(none, vec![]), call(sum, vec![var(k), int(0)])),
        ]))));
    m.define(main, vec![k], TypeId::INT, body);
    tail::loopify(&mut m);
    m
}

fn main() {
    for (label, rules) in [("all", Rules::all()), ("default", Rules::default())] {
        let mut m = module();
        let stats = opt::run_with(&mut m, &CoreFns::default(), Options { rules, ..Options::default() });
        println!("== {label} locals={}", m.locals.len());
        println!("{:?}", (stats.zeta, stats.beta, stats.eta, stats.iota, stats.delta, stats.constant, stats.algebra, stats.cse, stats.deopt, stats.passes, stats.invariant_vars, stats.hoist));
        print!("{}", dump(&m));
    }
}
