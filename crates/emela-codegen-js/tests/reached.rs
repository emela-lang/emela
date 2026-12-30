//! Which functions and constructors the output declares. Builds IR by hand, emits JS and lists its
//! top-level declarations.

use emela_codegen_js::{Options, RuntimeMode, emit_module, emit_module_exporting};
use emela_core::build::*;
use emela_core::*;

/// Checks that the hand-built IR is well typed (`emela_core::verify`).
fn assert_well_typed(m: &Module) {
    if let Err(errors) = verify(m) {
        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
        panic!("ill-typed IR:\n{}", lines.join("\n"));
    }
}

fn options() -> Options {
    Options {
        runtime: RuntimeMode::Import(None),
    }
}

/// The names the output declares at the top level, in order.
fn declared(js: &str) -> Vec<&str> {
    js.lines()
        .filter_map(|line| {
            let rest = line
                .strip_prefix("function ")
                .or_else(|| line.strip_prefix("const "))?;
            rest.split(['(', ' ']).next()
        })
        .collect()
}

fn function(m: &mut Module, name: &str, exported: bool, ret: TypeId, body: Expr) -> FnId {
    let f = m.declare(name, exported);
    m.define(f, vec![], ret, body);
    f
}

fn enum_(m: &mut Module, name: &str, variants: Vec<VariantDef>, error: bool) -> EnumId {
    m.add_enum(EnumDef {
        name: name.into(),
        params: 0,
        variants,
        error,
        external: false,
    })
}

/// The pattern of a constructor without fields.
fn unit_pat(ctor: CtorRef) -> Pat {
    Pat::Ctor {
        ctor,
        fields: vec![],
    }
}

#[test]
fn a_function_that_nothing_reaches_is_not_declared() {
    let mut m = Module::new();
    let inner = function(&mut m, "inner", false, TypeId::INT, int(1));
    let called = function(&mut m, "called", false, TypeId::INT, call(inner, vec![]));
    let value = function(&mut m, "value", false, TypeId::INT, int(2));
    let only_dead = function(&mut m, "only_dead", false, TypeId::INT, int(3));
    function(&mut m, "dead", false, TypeId::INT, call(only_dead, vec![]));
    // A function value takes the evidence table.
    let no_evidence = Expr::Provide {
        base: None,
        bindings: vec![],
    };
    let main = Expr::Tuple(vec![
        call(called, vec![]),
        call_value(fn_ref(value), vec![no_evidence]),
    ]);
    let ret = m.tuple(vec![TypeId::INT, TypeId::INT]);
    function(&mut m, "main", true, ret, main);
    assert_well_typed(&m);

    let js = emit_module(&m, &options());
    assert_eq!(declared(&js), ["inner", "called", "value", "main"]);
}

/// The functions of the tests a filter leaves out are not in the output of the others.
#[test]
fn the_functions_the_caller_exports_are_reached() {
    let mut m = Module::new();
    let helper = function(&mut m, "helper", false, TypeId::INT, int(1));
    let first = function(&mut m, "first", false, TypeId::INT, call(helper, vec![]));
    function(&mut m, "second", false, TypeId::INT, int(2));
    assert_well_typed(&m);

    let js = emit_module_exporting(&m, &options(), &[first]);
    assert_eq!(declared(&js), ["helper", "first"]);
}

/// Loading the module of the host may have effects of its own, so its import does not depend on
/// what the optimiser leaves of the calls.
#[test]
fn an_external_function_keeps_its_import() {
    let mut m = Module::new();
    let f = m.declare("ping", false);
    m.define_external(
        f,
        vec![],
        TypeId::UNIT,
        External {
            bindings: vec![ExternalBinding {
                target: "js".into(),
                host: HostRef::Import {
                    module: HostModule::Named("host".into()),
                    name: "ping".into(),
                },
            }],
            pure: false,
        },
    );
    function(&mut m, "main", true, TypeId::UNIT, unit());
    assert_well_typed(&m);

    let js = emit_module(&m, &options());
    assert_eq!(declared(&js), ["ping", "main"]);
    assert!(js.contains(r#" from "host";"#), "{js}");
}

#[test]
fn only_the_constructors_built_are_declared() {
    let mut m = Module::new();
    let color = enum_(
        &mut m,
        "Color",
        vec![VariantDef::unit("Red"), VariantDef::unit("Blue")],
        false,
    );
    let of = |variant| CtorRef {
        enum_id: color,
        variant,
    };
    // The pattern `Blue` reads the index of the variant.
    let body = match_(
        ctor(of(0), vec![]),
        vec![arm(unit_pat(of(1)), int(1)), arm(unit_pat(of(0)), int(0))],
    );
    function(&mut m, "main", true, TypeId::INT, body);
    assert_well_typed(&m);

    let js = emit_module(&m, &options());
    assert_eq!(declared(&js), ["Color$Red", "main"]);
}

/// An error has a descriptor where a value of it is built and where an `escape` names it. The
/// descriptor of an error with a written Show calls the function of the impl.
#[test]
fn the_descriptor_of_an_error_reaches_the_function_that_shows_it() {
    let mut m = Module::new();
    let mut error = |name: &str| {
        let enum_id = enum_(&mut m, name, vec![VariantDef::unit(name)], true);
        CtorRef {
            enum_id,
            variant: 0,
        }
    };
    let (raised, caught, unused) = (error("Raised"), error("Caught"), error("Unused"));
    for (e, name) in [(raised, "show_raised"), (unused, "show_unused")] {
        let show = m.declare(name, false);
        let ty = m.enum_type(e.enum_id, vec![]);
        let v = m.local("v", ty);
        m.define(show, vec![v], TypeId::STRING, string(name));
        m.error_display.insert(e.enum_id, ErrorDisplay::Impl(show));
    }
    let body = escape(
        fail(ctor(raised, vec![])),
        vec![arm(unit_pat(caught), unit())],
    );
    let main = m.declare("main", true);
    m.define(main, vec![], TypeId::UNIT, body);
    m.functions[main].fails = true;
    assert_well_typed(&m);

    let js = emit_module(&m, &options());
    assert_eq!(
        declared(&js),
        [
            "$err$Raised",
            "$err$Caught",
            "Raised$Raised",
            "show_raised",
            "main"
        ]
    );
}
