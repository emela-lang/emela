//! Records and tuples that the WASM backend holds by value in WASM locals (E1, steps 1–5).
//!
//! Eligibility and the leaf layout are shared with the C backend in
//! `emela_lir::analysis::values` ([`Options::wasm`](emela_lir::analysis::values::Options::wasm)).
//! A record (`type Point(x: Int, y: Int)`, an enum with exactly one variant) or a tuple whose
//! leaves are all `i32`, `i64` or `f64` has a layout whose leaves are a **span of WASM locals**:
//! one local per scalar leaf of the layout, in field order. A nested record or tuple expands in
//! place, so the leaves are the slots a box of the value would have (`8` bytes each). The WASM
//! Heap IR is unchanged: these values still have [`Repr::Ref`](emela_lir::Repr::Ref) there; only
//! the emitter's local layout differs.
//!
//! # Escape boundaries
//!
//! A value held in locals is boxed where a reference is stored and unboxed where one is read
//! back (E1 step 5): a list head, an enum payload field, a closure capture and environment slot,
//! `Any`, and an array element. A box is an ordinary heap object whose slots are the value's
//! scalar leaves, with a descriptor whose `refs` are all false (the C backend's
//! `em_box_value`/`layout_desc`). The box is a reference owned by the containing list, enum,
//! closure or array; the local copy of the value owns nothing, so `dup`/`drop` stay no-ops for it.
//! A read of an inline all-scalar array element whose destination is held by value needs no box
//! at all: `ArrayGetOr`/`ArrayLoadUnchecked` load its leaves directly (E2 step 3).
//!
//! # The call ABI and exclusions
//!
//! Every call of a function type uses one signature. A function whose WASM signature no other
//! calling convention sees (not exported, external, a const, the entry, an error `show` function)
//! follows the layouts: an `Agg` parameter is its leaves, and an `Agg` result is zero or several
//! WASM results. A suspending function follows the same rule; only a multi-leaf result that
//! crosses the runtime's one-word resume channel stays boxed. See
//! [`emela_lir::analysis::values`] for the whole-module exclusion rules.
//!
//! # The layout
//!
//! Unlike C, padding after a 32-bit field is not a leaf: every WASM local has its own type, so
//! `Mixed(n: Int, f: Float)` is two locals (`i32`, `f64`) rather than a padded struct. The number
//! of leaves is still the number of 8-byte slots a box of the value has, which is what the escape
//! boundaries store (E1 step 5).

use emela_core::TypeId;
pub(crate) use emela_lir::analysis::values::Layout;
use emela_lir::analysis::values::{Options, Values as SharedValues};
use emela_lir::{FnId, Module};

/// The types of a module that can be held by value, with their layouts.
#[derive(Debug)]
pub(crate) struct Values<'m>(SharedValues<'m>);

impl<'m> Values<'m> {
    /// The layouts of `m`, for the types the whole module uses in a way the emitter converts.
    ///
    /// `roots` are the functions the entry calls directly before any IR body (the monomorphized
    /// `main`, or the test functions): their signatures are not flattened, because the entry
    /// thunk calls them with the boxed form.
    pub(crate) fn new(m: &'m Module, roots: &[FnId]) -> Values<'m> {
        Values(SharedValues::new(m, Options::wasm(roots)))
    }

    /// No layouts: every value keeps its boxed representation.
    pub(crate) fn none(m: &'m Module) -> Values<'m> {
        Values(SharedValues::none(m))
    }

    /// The index of the layout of `ty`, if it is held by value.
    pub(crate) fn index(&self, ty: TypeId) -> Option<usize> {
        self.0.index(ty)
    }

    pub(crate) fn get(&self, index: usize) -> &Layout {
        self.0.get(index)
    }

    /// Whether any type of the module is held by value. A function with no such type needs no
    /// scratch local for a box.
    pub(crate) fn any(&self) -> bool {
        self.0.any()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use emela_core::{EffectDef, EnumDef, OpDef, Type, VariantDef};
    use emela_lir::analysis::values::{FieldSpan, all_scalar};
    use emela_lir::{Callee, Const, FnBuilder, Operand, Repr, Term, Value};

    /// The layouts of a module with one function, whose body `build` writes. The module is
    /// leaked, so that the layouts can borrow it for the length of a test.
    fn values_of(
        core: emela_core::Module,
        build: impl FnOnce(&mut FnBuilder<'_>),
    ) -> Values<'static> {
        let mut m = Module::new(core);
        let mut b = FnBuilder::new(&m.core, "f");
        build(&mut b);
        b.term(Term::Return(None));
        let f = b.finish();
        m.add(f);
        let m: &'static Module = Box::leak(Box::new(m));
        Values::new(m, &[])
    }

    /// A module with one function holding a value of each type `make` returns.
    fn values_with(
        make: impl FnOnce(&mut emela_core::Module) -> Vec<TypeId>,
    ) -> (Values<'static>, Vec<TypeId>) {
        let mut core = emela_core::Module::new();
        let types = make(&mut core);
        let values = values_of(core, |b| {
            for &ty in &types {
                b.assign("v", ty, Value::Const(Const::Unit));
            }
        });
        (values, types)
    }

    fn record(core: &mut emela_core::Module, name: &str, fields: Vec<(&str, TypeId)>) -> TypeId {
        let def = EnumDef {
            name: name.to_owned(),
            params: 0,
            variants: vec![VariantDef::named(name, fields)],
            error: false,
            external: false,
        };
        let id = core.add_enum(def);
        core.types.enum_type(id, vec![])
    }

    #[test]
    fn a_record_of_floats_is_held_by_value() {
        let (values, types) = values_with(|core| {
            vec![record(
                core,
                "Body",
                vec![
                    ("x", TypeId::FLOAT),
                    ("y", TypeId::FLOAT),
                    ("mass", TypeId::FLOAT),
                ],
            )]
        });
        let i = values.index(types[0]).expect("a value");
        let l = values.get(i);
        assert_eq!(l.name, "Body");
        assert_eq!(l.leaves, [Repr::F64, Repr::F64, Repr::F64]);
        assert_eq!(l.slots(), 3);
        assert_eq!(l.field(2), FieldSpan { start: 2, len: 1 });
    }

    #[test]
    fn a_32_bit_field_is_its_own_leaf() {
        // Unlike C, the padding after an `Int` is not a leaf: a wasm local has its own type.
        let (values, types) = values_with(|core| {
            vec![record(
                core,
                "Mixed",
                vec![("n", TypeId::INT), ("f", TypeId::FLOAT)],
            )]
        });
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!(l.leaves, [Repr::I32, Repr::F64]);
        assert_eq!(l.slots(), 2);
        assert_eq!(l.field(0), FieldSpan { start: 0, len: 1 });
        assert_eq!(l.field(1), FieldSpan { start: 1, len: 1 });
    }

    #[test]
    fn a_nested_record_is_held_inline() {
        let (values, types) = values_with(|core| {
            let inner = record(core, "Point", vec![("x", TypeId::INT), ("y", TypeId::INT)]);
            vec![record(
                core,
                "Pair",
                vec![("left", inner), ("right", inner), ("n", TypeId::INT)],
            )]
        });
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!(
            l.leaves,
            [Repr::I32, Repr::I32, Repr::I32, Repr::I32, Repr::I32]
        );
        assert_eq!(l.slots(), 5, "two two-leaf points and one Int");
        assert_eq!(l.field(0), FieldSpan { start: 0, len: 2 });
        assert_eq!(l.field(1), FieldSpan { start: 2, len: 2 });
        assert_eq!(l.field(2), FieldSpan { start: 4, len: 1 });
    }

    #[test]
    fn a_tuple_is_held_by_value() {
        let (values, types) =
            values_with(|core| vec![core.tuple(vec![TypeId::INT, TypeId::FLOAT])]);
        let l = values.get(values.index(types[0]).expect("a value"));
        assert_eq!(l.name, "tuple");
        assert_eq!(l.leaves, [Repr::I32, Repr::F64]);
    }

    #[test]
    fn a_field_that_is_a_reference_keeps_the_box() {
        let (values, types) =
            values_with(|core| vec![record(core, "Named", vec![("name", TypeId::STRING)])]);
        assert_eq!(values.index(types[0]), None);
    }

    #[test]
    fn an_enum_with_several_variants_keeps_the_box() {
        let (values, types) = values_with(|core| {
            let def = EnumDef {
                name: "Shape".to_owned(),
                params: 0,
                variants: vec![
                    VariantDef::positional("Circle", vec![TypeId::FLOAT]),
                    VariantDef::unit("Empty"),
                ],
                error: false,
                external: false,
            };
            let id = core.add_enum(def);
            vec![core.types.enum_type(id, vec![])]
        });
        assert_eq!(values.index(types[0]), None);
    }

    #[test]
    fn a_value_in_a_cell_keeps_the_box() {
        // A cell stores its content as a word, so the whole program holds the record boxed.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let cell = core.types.cell(rec);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            b.assign(
                "c",
                cell,
                Value::Builtin {
                    op: emela_core::Builtin::CellNew,
                    args: vec![Operand::Var(p)],
                },
            );
        });
        assert_eq!(values.index(rec), None);
    }

    /// Whether `Point` is held by value in a module that passes a function returning it, or a list
    /// of it, to an operation with `type_params` type parameters of its own.
    fn by_value_as_a_result_for_an_operation(type_params: usize, list: bool) -> bool {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let result = if list { core.list(rec) } else { rec };
        let task = core.fn_type(Vec::new(), result);
        let a = core.type_param(0);
        let param = if type_params == 0 {
            task
        } else {
            core.fn_type(Vec::new(), a)
        };
        let start = OpDef {
            type_params,
            ..OpDef::new("start", vec![param], TypeId::UNIT)
        };
        let effect = core.add_effect(EffectDef::new("Group", vec![start]));
        let group = core.handler(effect);
        let values = values_of(core, |b| {
            b.assign("p", rec, Value::Const(Const::Unit));
            let handler = b.assign("h", group, Value::Const(Const::Unit));
            let f = b.assign("f", task, Value::Const(Const::Unit));
            b.let_(
                None,
                Value::Call {
                    callee: Callee::Op {
                        handler,
                        effect,
                        op: 0,
                    },
                    args: vec![Operand::Var(f)],
                    suspends: false,
                    on_fail: None,
                },
            );
        });
        values.index(rec).is_some()
    }

    #[test]
    fn a_result_for_an_operation_with_type_parameters_keeps_the_box() {
        // Its one implementation takes the result as a reference, whatever the type is.
        assert!(by_value_as_a_result_for_an_operation(0, false));
        assert!(!by_value_as_a_result_for_an_operation(1, false));
        // A list is one already, whatever it holds.
        assert!(by_value_as_a_result_for_an_operation(1, true));
    }

    #[test]
    fn a_value_in_a_list_is_held_by_value() {
        // A list cell's head is boxed at the boundary, so the record is still a value (E1
        // step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let list = core.types.list(rec);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            b.assign(
                "xs",
                list,
                Value::List {
                    elems: vec![Operand::Var(p)],
                    tail: None,
                },
            );
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_in_an_enum_payload_is_held_by_value() {
        // A field of a boxed enum is boxed; a read of it into a value is unboxed.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let def = EnumDef {
            name: "Maybe".to_owned(),
            params: 0,
            variants: vec![
                VariantDef::positional("Some", vec![rec]),
                VariantDef::unit("None"),
            ],
            error: false,
            external: false,
        };
        let id = core.add_enum(def);
        let maybe = core.types.enum_type(id, vec![]);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            let m = b.assign(
                "m",
                maybe,
                Value::Make {
                    ctor: emela_core::CtorRef {
                        enum_id: id,
                        variant: 0,
                    },
                    args: vec![Operand::Var(p)],
                },
            );
            b.assign(
                "q",
                rec,
                Value::Field {
                    base: m,
                    ctor: emela_core::CtorRef {
                        enum_id: id,
                        variant: 0,
                    },
                    index: 0,
                },
            );
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_captured_by_a_closure_is_held_by_value() {
        // A capture is a closure slot; the capture is boxed at construction and unboxed by
        // `env_get` (E1 step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let fty = core.fn_type(Vec::new(), TypeId::INT);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        let p = f.assign("p", rec, Value::Const(Const::Unit));
        f.assign(
            "c",
            fty,
            Value::MakeClosure {
                function: g,
                captures: vec![p],
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_crossing_any_is_held_by_value() {
        // `Any` boxes the value into a one-slot reference; a conversion back unboxes it (E1
        // step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            let p = b.assign("p", rec, Value::Const(Const::Unit));
            b.assign("a", TypeId::ANY, Value::Coerce(p));
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_round_trips_through_any_in_the_emitter() {
        // A value boxed for `Any` and unboxed back: the emitter's `Coerce` path in both
        // directions (E1 step 5). The source language has no value of `Any`, so this exercises
        // the lowering with a hand-built module.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let ctor = emela_core::CtorRef {
            enum_id: match core.ty(rec) {
                Type::Enum(id, _) => *id,
                _ => unreachable!(),
            },
            variant: 0,
        };
        let mut m = Module::new(core);
        let mut f = FnBuilder::new(&m.core, "main");
        let p = f.assign(
            "p",
            rec,
            Value::Make {
                ctor,
                args: vec![Operand::Const(Const::Int(3))],
            },
        );
        let a = f.assign("a", TypeId::ANY, Value::Coerce(p));
        let q = f.assign("q", rec, Value::Coerce(a));
        f.assign(
            "n",
            TypeId::INT,
            Value::Field {
                base: q,
                ctor,
                index: 0,
            },
        );
        f.term(Term::Return(None));
        let main = m.add(f.finish());
        emela_lir::to_heap_with_options(&mut m, false, emela_lir::opt::Options::default());
        if let Err(errors) = emela_lir::verify(&m) {
            panic!("{errors:?}");
        }
        let out = crate::emit::emit(
            &m,
            &crate::emit::Run::Main(Some(main)),
            &[],
            crate::WasmOptions {
                values: true,
                ..crate::WasmOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        wasmparser::validate(&out.module).expect("the module is valid");
        let boxed = crate::emit::emit(
            &m,
            &crate::emit::Run::Main(Some(main)),
            &[],
            crate::WasmOptions::boxed(),
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        wasmparser::validate(&boxed.module).expect("the boxed module is valid");
        assert_ne!(
            out.module, boxed.module,
            "the value must cross `Any` as a box of its leaves"
        );
    }

    #[test]
    fn a_value_in_an_array_is_held_by_value() {
        // An array element is boxed per element until E2's inline form (E1 step 5).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let array = core.types.intern(Type::Array(rec));
        let values = values_of(core, |b| {
            b.assign("p", rec, Value::Const(Const::Unit));
            b.assign("xs", array, Value::Const(Const::Unit));
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_value_mapped_into_an_array_is_held_by_value() {
        // The `map_range` loop boxes the leaves the closure returns.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let array = core.types.intern(Type::Array(rec));
        let values = values_of(core, |b| {
            let c = b.assign("c", TypeId::ANY, Value::Const(Const::Unit));
            b.assign("p", rec, Value::Const(Const::Unit));
            b.assign(
                "xs",
                array,
                Value::Builtin {
                    op: emela_core::Builtin::ArrayMapRange,
                    args: vec![
                        Operand::Const(Const::Int(0)),
                        Operand::Const(Const::Int(3)),
                        Operand::Var(c),
                    ],
                },
            );
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_direct_function_result_is_held_by_value() {
        // The function's value is never taken, so its wasm signature is flattened and the
        // result is a span (E1 step 3).
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_ret(rec);
            b.assign("p", rec, Value::Const(Const::Unit));
        });
        assert_eq!(
            values.get(values.index(rec).expect("a value")).leaves,
            [Repr::I32]
        );
    }

    #[test]
    fn a_direct_function_parameter_is_held_by_value() {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.param("p", rec);
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn an_argument_of_a_direct_call_is_held_by_value() {
        // The record crosses the flattened signature as its leaf, not as a reference.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.param("p", rec);
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        let p = f.assign("p", rec, Value::Const(Const::Unit));
        f.let_(
            None,
            Value::Call {
                callee: Callee::Direct(g),
                args: vec![Operand::Var(p)],
                suspends: false,
                on_fail: None,
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_function_whose_value_is_taken_keeps_the_value_abi() {
        // A `MakeClosure` target is entered by `call_indirect`, which now uses the same layouts
        // as a direct call: the function type does not box the record.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let fty = core.fn_type(vec![rec], TypeId::UNIT);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.param("p", rec);
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        f.assign(
            "c",
            fty,
            Value::MakeClosure {
                function: g,
                captures: Vec::new(),
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert_eq!(
            values.get(values.index(rec).expect("a value")).leaves,
            [Repr::I32]
        );
    }

    #[test]
    fn an_indirect_call_parameter_is_held_by_value() {
        // The closure takes the record, so both the closure's signature and the call's type are
        // its leaf.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let fty = core.fn_type(vec![rec], TypeId::UNIT);
        let mut m = Module::new(core);
        let mut g = FnBuilder::new(&m.core, "g");
        g.param("p", rec);
        g.term(Term::Return(None));
        let g = m.add(g.finish());
        let mut f = FnBuilder::new(&m.core, "f");
        let c = f.assign(
            "c",
            fty,
            Value::MakeClosure {
                function: g,
                captures: Vec::new(),
            },
        );
        let p = f.assign("p", rec, Value::Const(Const::Unit));
        f.let_(
            None,
            Value::Call {
                callee: Callee::Indirect(c),
                args: vec![Operand::Var(p)],
                suspends: false,
                on_fail: None,
            },
        );
        f.term(Term::Return(None));
        m.add(f.finish());
        let m: &'static Module = Box::leak(Box::new(m));
        let values = Values::new(m, &[]);
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_suspending_function_parameter_is_held_by_value() {
        // The wrapper, the state-machine body, the trampoline and every call of the type use one
        // signature derived from the layout, so the parameter flattens.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_suspends();
            b.param("p", rec);
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_one_leaf_suspending_result_is_held_by_value() {
        // The resume channel carries one word, which a one-leaf result is.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Meter", vec![("v", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_suspends();
            b.set_ret(rec);
        });
        assert!(values.index(rec).is_some());
    }

    #[test]
    fn a_multi_leaf_suspending_result_keeps_the_box() {
        // The trampoline reports the result through the runtime's one-word resume channel.
        let mut core = emela_core::Module::new();
        let rec = record(
            &mut core,
            "Pair",
            vec![("a", TypeId::INT), ("b", TypeId::INT)],
        );
        let values = values_of(core, |b| {
            b.set_suspends();
            b.set_ret(rec);
        });
        assert_eq!(values.index(rec), None);
    }

    #[test]
    fn a_multi_leaf_suspending_operation_result_keeps_the_box() {
        // The one-word resume channel carries it, whether or not an implementation suspends.
        let mut core = emela_core::Module::new();
        let rec = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let mut op = emela_core::OpDef::new("tick", Vec::new(), rec);
        op.suspend = true;
        core.add_effect(emela_core::EffectDef {
            name: "Tick".to_owned(),
            decl: "Tick".to_owned(),
            args: Vec::new(),
            ops: vec![op],
            label_of: None,
            display: None,
        });
        let values = values_of(core, |b| {
            b.assign("p", rec, Value::Const(Const::Unit));
        });
        assert_eq!(values.index(rec), None);
    }

    #[test]
    fn an_exported_function_keeps_the_box() {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_exported();
            b.param("p", rec);
        });
        assert_eq!(values.index(rec), None);
    }

    #[test]
    fn a_const_function_keeps_the_box() {
        // The const wrapper stores its result in one word of a static cell.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        let values = values_of(core, |b| {
            b.set_constant();
            b.set_ret(rec);
            b.assign("p", rec, Value::Const(Const::Unit));
        });
        assert_eq!(values.index(rec), None);
    }

    // ---- the pure all-scalar predicate used for inline array elements (E2) ----

    #[test]
    fn an_all_scalar_record_has_an_array_layout() {
        let mut core = emela_core::Module::new();
        let rec = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let l = all_scalar(&core, rec).expect("an all-scalar record");
        assert_eq!(l.leaves, [Repr::I32, Repr::I32]);
        assert_eq!(l.slots(), 2);
    }

    #[test]
    fn an_all_scalar_tuple_has_an_array_layout() {
        let mut core = emela_core::Module::new();
        let t = core.tuple(vec![TypeId::INT64, TypeId::FLOAT]);
        let l = all_scalar(&core, t).expect("an all-scalar tuple");
        assert_eq!(l.leaves, [Repr::I64, Repr::F64]);
    }

    #[test]
    fn a_scalar_is_not_an_inline_element() {
        // A scalar array keeps its one-word element (stride 1); only a record or tuple has an
        // inline layout.
        let core = emela_core::Module::new();
        assert!(all_scalar(&core, TypeId::INT).is_none());
        assert!(all_scalar(&core, TypeId::FLOAT).is_none());
    }

    #[test]
    fn a_reference_field_has_no_array_layout() {
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Named", vec![("name", TypeId::STRING)]);
        assert!(all_scalar(&core, rec).is_none());
    }

    #[test]
    fn an_empty_record_has_no_array_layout() {
        let mut core = emela_core::Module::new();
        let def = EnumDef {
            name: "Empty".to_owned(),
            params: 0,
            variants: vec![VariantDef::unit("Empty")],
            error: false,
            external: false,
        };
        let id = core.add_enum(def);
        let ty = core.types.enum_type(id, vec![]);
        assert!(all_scalar(&core, ty).is_none());
    }

    #[test]
    fn a_multi_variant_enum_has_no_array_layout() {
        let mut core = emela_core::Module::new();
        let def = EnumDef {
            name: "Shape".to_owned(),
            params: 0,
            variants: vec![
                VariantDef::positional("Circle", vec![TypeId::FLOAT]),
                VariantDef::unit("Empty"),
            ],
            error: false,
            external: false,
        };
        let id = core.add_enum(def);
        let ty = core.types.enum_type(id, vec![]);
        assert!(all_scalar(&core, ty).is_none());
    }

    #[test]
    fn a_nested_record_expands_into_the_inline_array_layout() {
        // A nested record of scalar fields expands in place: it has no reference leaf, so the
        // array element is still a flat span of 8-byte scalar slots when the record is held by
        // value.
        let mut core = emela_core::Module::new();
        let inner = record(
            &mut core,
            "Point",
            vec![("x", TypeId::INT), ("y", TypeId::INT)],
        );
        let outer = record(&mut core, "Line", vec![("a", inner), ("b", inner)]);
        let layout = all_scalar(&core, outer).expect("a nested all-scalar record");
        assert_eq!(layout.slots(), 4);
        assert_eq!(layout.size, 32);
        assert!(layout.nested);
    }

    #[test]
    fn a_type_used_as_a_parameter_still_has_an_array_layout() {
        // The array predicate is pure: it does not inherit the exclusion of a function whose
        // signature is not flattened, so an array of the type can still store it inline.
        let mut core = emela_core::Module::new();
        let rec = record(&mut core, "Point", vec![("x", TypeId::INT)]);
        assert_eq!(all_scalar(&core, rec).expect("a pure layout").slots(), 1);
        let values = values_of(core, |b| {
            b.set_exported();
            b.param("p", rec);
        });
        assert_eq!(
            values.index(rec),
            None,
            "the signature of an exported function keeps it boxed"
        );
    }
}
