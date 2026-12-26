//! Modules built by hand that suspend or start tasks. Those run on the scheduler of the bundled
//! `Rootstock.Scheduler`, so such a module starts as the lowered bundled sources ([`module`]), and
//! what it does not reach is dropped before it is emitted ([`reached`]).

#![allow(dead_code)]

#[path = "../../emela-core/tests/support/mod.rs"]
mod support;

use emela_core::*;

/// A module with the bundled sources, for `Module::new()`.
pub fn module() -> Module {
    // It makes the suspending copy of `attempt`.
    let src = "import Std.Exit.{Exit}\n\npub fn attempted(f: fn() -> () uses { Async }) -> () uses { Async } {\n  Exit.attempt(f) match { _ -> () }\n}\n";
    support::lower_all(src, "js")
}

/// The function `name` of the scheduler, the copy that `suspends` or not.
pub fn function(m: &Module, name: &str, suspends: bool) -> FnId {
    let name = format!("Rootstock.Scheduler.{name}");
    let mut found = m.functions.iter();
    // A copy that suspends may be named after the one that does not.
    let found = found.find(|(_, f)| {
        f.suspends == suspends && f.name.split("$suspend").next() == Some(name.as_str())
    });
    found.unwrap_or_else(|| panic!("no function {name}")).0
}

/// `call`, of the type `ret`, run to its end in place, as lowering writes a call that may wait in a
/// function that does not suspend.
pub fn in_place(m: &mut Module, ret: TypeId, call: Expr) -> Expr {
    let f = function(m, "in_place", false);
    let errors = m.intern(Type::Set(SetSummary::default()));
    let ev = m.local("ev", TypeId::EVIDENCE);
    let ty = m.intern(Type::Fn(FnType {
        params: Vec::new(),
        ret,
        fails: false,
        suspends: true,
        ev: true,
        uses: false,
        sets: None,
    }));
    let run = Expr::Lambda {
        params: vec![ev],
        ty,
        body: Box::new(call),
        suspends: true,
    };
    let exit = Expr::Call {
        callee: Callee::Direct {
            f,
            ty_args: vec![ret, errors],
        },
        args: vec![run],
        fails: false,
        suspends: false,
    };
    let enum_id = enum_id(m, "Std.Exit.Exit");
    let cause = enum_id_type(m, "Std.Cause.Cause", errors);
    let (value, cause) = (m.local("value", ret), m.local("cause", cause));
    let arm = |variant, x, body| Arm {
        pat: Pat::Ctor {
            ctor: CtorRef { enum_id, variant },
            fields: vec![Pat::Bind(x)],
        },
        guard: None,
        body,
    };
    let raise = Expr::Fiber {
        op: FiberOp::CauseRaise { fails: false },
        args: vec![Expr::Var(cause)],
    };
    Expr::Match {
        scrutinee: Box::new(exit),
        arms: vec![arm(0, value, Expr::Var(value)), arm(1, cause, raise)],
    }
}

fn enum_id_type(m: &mut Module, name: &str, arg: TypeId) -> TypeId {
    let id = enum_id(m, name);
    m.intern(Type::Enum(id, vec![arg]))
}

/// The type of the bundled sources with the IR name `name`.
pub fn enum_id(m: &Module, name: &str) -> EnumId {
    let found = m.enums.iter().find(|(_, e)| e.name == name);
    found.unwrap_or_else(|| panic!("no type {name}")).0
}

/// The copy of `m` with what `main` and the target reach.
pub fn reached(m: &Module) -> Module {
    let main = m.functions.iter().find(|(_, f)| f.name == "main");
    reached_from(m, &[main.expect("a main").0]).0
}

/// The copy of `m` with what `roots` and the target reach, and `roots` in it.
pub fn reached_from(m: &Module, roots: &[FnId]) -> (Module, Vec<FnId>) {
    let scheduler = m.scheduler.as_ref().expect("a module of `module`");
    let all: Vec<FnId> = roots.iter().copied().chain(scheduler.functions()).collect();
    let (mut out, copies) = monomorphize_from(m, &all);
    let mut copies: Vec<FnId> = copies.iter().map(|f| f.expect("not generic")).collect();
    let functions = copies.split_off(roots.len());
    out.scheduler = Some(Scheduler::new(functions.try_into().expect("as many")));
    (out, copies)
}

/// The emitted `js` without the functions and types of the bundled sources, for the snapshots.
pub fn own(js: &str) -> String {
    let bundled = |line: &str| {
        let mut words = line.split([' ', '(']);
        let name = words.find(|w| !matches!(*w, "export" | "function" | "function*" | "const"));
        name.is_some_and(|n| {
            let n = n.trim_start_matches("$err$").trim_start_matches("$show$");
            [
                "Rootstock_",
                "Std_",
                "Option",
                "Prelude_",
                "List_",
                "Map_",
                "String_",
                "Int_",
            ]
            .iter()
            .any(|p| n.starts_with(p))
        })
    };
    let mut out = String::new();
    let mut inside = false;
    for line in js.lines() {
        if line.starts_with("import ") && line.contains("runtime") {
            // What is imported follows from the functions left out too.
            out.push_str("import { … } from \"./emela_runtime.mjs\";\n");
            continue;
        }
        if inside {
            inside = line != "}";
            continue;
        }
        if bundled(line) {
            inside = line.ends_with('{');
            continue;
        }
        if line.is_empty() && out.ends_with("\n\n") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}
