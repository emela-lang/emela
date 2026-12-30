//! IR parts for checking suspension (spec 14.5), shared by `run/effects.rs` and `test_runner.rs`.

#![allow(dead_code)]

use emela_core::build::*;
use emela_core::*;

/// An external function calling the host function `path` (a global reference). With `suspends`,
/// it is an `@external suspend fn`.
pub fn external(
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

/// An external function awaiting `Promise.resolve(x)`.
pub fn resolve(m: &mut Module) -> FnId {
    external(
        m,
        "resolve",
        "Promise.resolve",
        vec![TypeId::INT],
        TypeId::INT,
        true,
    )
}

/// `setTimeout(callback, ms)`．
pub fn set_timeout(m: &mut Module) -> FnId {
    let callback = m.fn_type(vec![], TypeId::UNIT);
    external(
        m,
        "set_timeout",
        "setTimeout",
        vec![callback, TypeId::INT],
        TypeId::UNIT,
        false,
    )
}

/// A suspend fn operation `Wait.forever` that never returns, and the handler `Never` implementing
/// it: it awaits `Promise.race([])`, which stays pending.
pub fn never(m: &mut Module) -> (FnId, EffectId) {
    let wait = m.add_effect(EffectDef::new(
        "Wait",
        vec![OpDef::suspend("forever", vec![], TypeId::UNIT)],
    ));
    let pending = external(
        m,
        "pending",
        "Promise.race",
        vec![TypeId::STRING],
        TypeId::UNIT,
        true,
    );
    let f = m.declare("Never", false);
    let op_ty = op_type(m, true);
    m.define(
        f,
        vec![],
        m.handler_type(wait),
        Expr::Handler {
            name: "Never".into(),
            effect: wait,
            // The empty string is an empty iterable.
            ops: vec![suspend_lambda(
                vec![],
                op_ty,
                call_suspends(pending, vec![string("")]),
            )],
        },
    );
    (f, wait)
}

/// `h.forever()`．
pub fn forever(wait: EffectId, h: Local) -> Expr {
    call_op(var(h), wait, 0, vec![], false, true)
}

/// `export suspend fn main() -> ret { body }`．
pub fn main(m: &mut Module, ret: TypeId, body: Expr) {
    let main = m.declare("main", true);
    m.functions[main].suspends = true;
    m.define(main, vec![], ret, body);
}

/// An external function calling `console.log(x)`.
pub fn log(m: &mut Module) -> FnId {
    external(
        m,
        "log",
        "console.log",
        vec![TypeId::STRING],
        TypeId::UNIT,
        false,
    )
}

/// A binding of handler `name` that calls `log(message)` on release. It has no operations of its
/// own (its `forever` returns at once).
pub fn released(m: &mut Module, log: FnId, h: Local, name: &str, message: &str) -> WithBind {
    let wait = m
        .effects
        .iter()
        .find(|(_, e)| e.name == "Wait")
        .map(|(id, _)| id)
        .expect("add Wait with never first");
    let op_ty = op_type(m, false);
    let handler = Expr::Handler {
        name: name.into(),
        effect: wait,
        ops: vec![lambda(vec![], op_ty, unit())],
    };
    WithBind::managed(h, handler, name, call(log, vec![string(message)]))
}

/// The type of `forever`'s implementation: `fn() -> ()`.
fn op_type(m: &mut Module, suspends: bool) -> TypeId {
    m.intern(Type::Fn(FnType {
        params: vec![],
        ret: TypeId::UNIT,
        fails: false,
        suspends,
        ev: false,
        uses: false,
        sets: None,
    }))
}
