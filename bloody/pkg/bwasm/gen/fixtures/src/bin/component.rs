//! Builds components with wasm-encoder 0.261.0 and prints them as Blood fixtures for
//! `component_tests.blood`. Each case here is built with the same calls there. Run from
//! `gen/fixtures`:
//!   cargo run --release --bin component > ../../component_fixtures_tests.blood
use std::borrow::Cow;
use wasm_encoder::*;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn p(t: PrimitiveValType) -> ComponentValType {
    ComponentValType::Primitive(t)
}

fn ext<'a>(name: &'a str, implements: Option<&'a str>, version: Option<&'a str>, id: Option<&'a str>) -> ComponentExternName<'a> {
    ComponentExternName {
        name: Cow::Borrowed(name),
        implements: implements.map(Cow::Borrowed),
        version_suffix: version.map(Cow::Borrowed),
        external_id: id.map(Cow::Borrowed),
    }
}

/// Every defined type, one call of each method with a few arguments.
/// The owners of type declarations the cases fill the same way.
trait TypeSink {
    fn d(&mut self) -> ComponentDefinedTypeEncoder<'_>;
    fn f(&mut self) -> ComponentFuncTypeEncoder<'_>;
}

impl TypeSink for InstanceType {
    fn d(&mut self) -> ComponentDefinedTypeEncoder<'_> {
        self.ty().defined_type()
    }
    fn f(&mut self) -> ComponentFuncTypeEncoder<'_> {
        self.ty().function()
    }
}

impl TypeSink for ComponentTypeSection {
    fn d(&mut self) -> ComponentDefinedTypeEncoder<'_> {
        self.defined_type()
    }
    fn f(&mut self) -> ComponentFuncTypeEncoder<'_> {
        self.function()
    }
}

fn defined_types<T: TypeSink>(t: &mut T) {
    use PrimitiveValType::*;
    for x in [Bool, S8, U8, S16, U16, S32, U32, S64, U64, F32, F64, Char, String, ErrorContext] {
        t.d().primitive(x);
    }
    t.d().record([("a", p(U32)), ("b-c", ComponentValType::Type(0))]);
    t.d().record(Vec::<(&str, ComponentValType)>::new());
    t.d().variant([("none", None), ("some", Some(p(String))), ("big", Some(ComponentValType::Type(300)))]);
    t.d().list(p(U8));
    t.d().list(ComponentValType::Type(70));
    t.d().map(p(String), ComponentValType::Type(1));
    t.d().fixed_length_list(p(F32), 4);
    t.d().fixed_length_list(ComponentValType::Type(2), 1000);
    t.d().tuple([p(U32), p(String), ComponentValType::Type(3)]);
    t.d().tuple(Vec::<ComponentValType>::new());
    t.d().flags(["read", "write", "ünï"]);
    t.d().enum_type(["io", "illegal-byte-sequence", "pipe"]);
    t.d().option(p(S64));
    t.d().result(None, None);
    t.d().result(Some(p(U32)), None);
    t.d().result(None, Some(ComponentValType::Type(5)));
    t.d().result(Some(ComponentValType::Type(6)), Some(p(String)));
    t.d().own(0);
    t.d().own(200);
    t.d().borrow(7);
    t.d().future(None);
    t.d().future(Some(ComponentValType::Type(9)));
    t.d().stream(None);
    t.d().stream(Some(p(U8)));
}

fn functions<T: TypeSink>(t: &mut T) {
    use PrimitiveValType::*;
    t.f().params(Vec::<(&str, ComponentValType)>::new()).result(None);
    t.f().params([("x", p(U32)), ("y", ComponentValType::Type(64))]).result(Some(p(String)));
    t.f().async_(true).params([("data", ComponentValType::Type(2))]).result(Some(ComponentValType::Type(4)));
    t.f().async_(false).params(Vec::<(&str, ComponentValType)>::new()).result(Some(ComponentValType::Type(13)));
}

fn module_type() -> ModuleType {
    let mut m = ModuleType::new();
    m.import("env", "f", EntityType::Function(0));
    m.ty().function([ValType::I32, ValType::I64], [ValType::F64]);
    m.alias_outer_core_type(1, 3);
    m.export("memory", EntityType::Memory(MemoryType { minimum: 1, maximum: None, memory64: false, shared: false, page_size_log2: None }));
    m
}

fn instance_type(counts: &mut Vec<u32>) -> InstanceType {
    let mut it = InstanceType::new();
    it.core_type().module(&module_type());
    it.core_type().core().function([ValType::I32], []);
    it.alias(Alias::Outer { kind: ComponentOuterAliasKind::Type, count: 1, index: 2 });
    it.export("error-code", ComponentTypeRef::Type(TypeBounds::Eq(0)));
    it.export("descriptor", ComponentTypeRef::Type(TypeBounds::SubResource));
    defined_types(&mut it);
    functions(&mut it);
    it.ty().resource(ValType::I32, None);
    it.export(ext("write-via-stream", None, None, None), ComponentTypeRef::Func(5));
    it.export(ext("[method]descriptor.read", Some("wasi:filesystem/types"), Some(".3.0"), Some("x-1")), ComponentTypeRef::Func(6));
    it.export("inner", ComponentTypeRef::Instance(3));
    it.alias(Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Instance, name: "i" });
    it.alias(Alias::Outer { kind: ComponentOuterAliasKind::CoreType, count: 2, index: 0 });
    counts.extend([it.core_type_count(), it.type_count(), it.instance_count(), it.len(), it.is_empty() as u32]);
    it
}

fn component_type(counts: &mut Vec<u32>) -> ComponentType {
    let mut ct = ComponentType::new();
    ct.core_type().module(&module_type());
    ct.ty().defined_type().list(p(PrimitiveValType::String));
    ct.ty().function().params([("a", p(PrimitiveValType::Bool))]).result(None);
    let inner = instance_type(counts);
    ct.ty().instance(&inner);
    ct.ty().component(&ComponentType::new());
    ct.ty().resource(ValType::I64, Some(3));
    ct.import("wasi:cli/stdout@0.3.0", ComponentTypeRef::Instance(3));
    ct.import(ext("[static]a.b", Some("x:y/z"), None, None), ComponentTypeRef::Type(TypeBounds::Eq(1)));
    ct.import("m", ComponentTypeRef::Module(0));
    ct.import("v", ComponentTypeRef::Value(p(PrimitiveValType::U8)));
    ct.import("vt", ComponentTypeRef::Value(ComponentValType::Type(1)));
    ct.export("c", ComponentTypeRef::Component(4));
    ct.export("f", ComponentTypeRef::Func(2));
    ct.alias(Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Type, name: "error-code" });
    ct.alias(Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Func, name: "f" });
    counts.extend([ct.core_type_count(), ct.type_count(), ct.instance_count()]);
    ct
}

/// The type sections: every defined type, function type, resource, instance type and component
/// type, and a core type section.
fn case_types(counts: &mut Vec<u32>) -> Vec<u8> {
    let mut c = Component::new();
    let mut core = CoreTypeSection::new();
    core.ty().module(&module_type());
    core.ty().core().function([], [ValType::I32]);
    counts.extend([core.len(), core.is_empty() as u32]);
    c.section(&core);
    let mut t = ComponentTypeSection::new();
    defined_types(&mut t);
    functions(&mut t);
    t.resource(ValType::I32, None);
    t.resource(ValType::I32, Some(200));
    let it = instance_type(counts);
    t.instance(&it);
    let ct = component_type(counts);
    t.component(&ct);
    counts.extend([t.len(), t.is_empty() as u32]);
    c.section(&t);
    c.finish()
}

fn all_options() -> Vec<CanonicalOption> {
    vec![
        CanonicalOption::UTF8,
        CanonicalOption::UTF16,
        CanonicalOption::CompactUTF16,
        CanonicalOption::Memory(0),
        CanonicalOption::Realloc(300),
        CanonicalOption::PostReturn(2),
        CanonicalOption::Async,
        CanonicalOption::Callback(4),
        CanonicalOption::CoreType(5),
        CanonicalOption::Gc,
    ]
}

/// Every canonical function, in a section of its own.
fn canonicals(s: &mut CanonicalFunctionSection) {
    s.lift(1, 2, all_options());
    s.lift(0, 0, []);
    s.lower(3, [CanonicalOption::UTF8, CanonicalOption::Memory(0)]);
    s.lower(200, []);
    s.resource_new(1);
    s.resource_drop(2);
    s.resource_rep(3);
    s.thread_spawn_ref(4);
    s.thread_spawn_indirect(5, 6);
    s.thread_available_parallelism();
    s.backpressure_inc();
    s.backpressure_dec();
    s.task_return(None, []);
    s.task_return(Some(ComponentValType::Type(13)), [CanonicalOption::Memory(0), CanonicalOption::UTF8]);
    s.task_return(Some(p(PrimitiveValType::U32)), []);
    s.task_cancel();
    s.context_get(ValType::I32, 0);
    s.context_set(ValType::I32, 1);
    s.subtask_drop();
    s.subtask_cancel(false);
    s.subtask_cancel(true);
    s.stream_new(6);
    s.stream_read(6, [CanonicalOption::Memory(0), CanonicalOption::Async]);
    s.stream_write(6, [CanonicalOption::Memory(0)]);
    s.stream_forward(6);
    s.stream_cancel_read(6, true);
    s.stream_cancel_write(6, false);
    s.stream_drop_readable(6);
    s.stream_drop_writable(6);
    s.future_new(9);
    s.future_read(9, [CanonicalOption::Memory(0), CanonicalOption::Async]);
    s.future_write(9, []);
    s.future_forward(9);
    s.future_cancel_read(9, false);
    s.future_cancel_write(9, true);
    s.future_drop_readable(9);
    s.future_drop_writable(9);
    s.error_context_new([CanonicalOption::UTF8, CanonicalOption::Memory(0)]);
    s.error_context_debug_message([CanonicalOption::UTF8, CanonicalOption::Memory(0), CanonicalOption::Realloc(1)]);
    s.error_context_drop();
    s.waitable_set_new();
    s.waitable_set_wait(0);
    s.waitable_set_poll(1);
    s.waitable_set_drop();
    s.waitable_join();
    s.thread_index();
    s.thread_new_indirect(7, 8);
    s.thread_resume_later();
    s.thread_suspend();
    s.thread_yield();
    s.thread_suspend_then_resume();
    s.thread_yield_then_resume();
    s.thread_suspend_then_promote();
    s.thread_yield_then_promote();
}

fn names() -> NameMap {
    let mut n = NameMap::new();
    n.append(0, "zero");
    n.append(300, "three hundred");
    n
}

/// The other sections, each built directly.
fn case_sections(counts: &mut Vec<u32>) -> Vec<u8> {
    let mut c = Component::new();
    let mut imports = ComponentImportSection::new();
    imports.import("wasi:cli/exit@0.3.0", ComponentTypeRef::Instance(0));
    imports.import(ext("a", Some("b:c/d"), Some(".1.2"), Some("e")), ComponentTypeRef::Func(1));
    imports.import(ext("only-id", None, None, Some("id")), ComponentTypeRef::Type(TypeBounds::SubResource));
    imports.import(ext("only-version", None, Some("+b"), None), ComponentTypeRef::Value(p(PrimitiveValType::Char)));
    counts.extend([imports.len(), imports.is_empty() as u32]);
    c.section(&imports);
    let mut aliases = ComponentAliasSection::new();
    for kind in [ComponentExportKind::Module, ComponentExportKind::Func, ComponentExportKind::Value, ComponentExportKind::Type, ComponentExportKind::Instance, ComponentExportKind::Component] {
        aliases.alias(Alias::InstanceExport { instance: 1, kind, name: "x" });
    }
    for kind in [ExportKind::Func, ExportKind::Table, ExportKind::Memory, ExportKind::Global, ExportKind::Tag] {
        aliases.alias(Alias::CoreInstanceExport { instance: 2, kind, name: "memory" });
    }
    for kind in [ComponentOuterAliasKind::CoreModule, ComponentOuterAliasKind::CoreType, ComponentOuterAliasKind::Type, ComponentOuterAliasKind::Component] {
        aliases.alias(Alias::Outer { kind, count: 1, index: 300 });
    }
    counts.extend([aliases.len(), aliases.is_empty() as u32]);
    c.section(&aliases);
    let mut core = InstanceSection::new();
    core.instantiate(0, [("wasi:cli/exit@0.3.0", ModuleArg::Instance(1)), ("$root", ModuleArg::Instance(2))]);
    core.instantiate(1, Vec::<(&str, ModuleArg)>::new());
    core.export_items([("0", ExportKind::Func, 3), ("$imports", ExportKind::Table, 0), ("memory", ExportKind::Memory, 0), ("g", ExportKind::Global, 1), ("t", ExportKind::Tag, 2)]);
    counts.extend([core.len(), core.is_empty() as u32]);
    c.section(&core);
    let mut canon = CanonicalFunctionSection::new();
    canonicals(&mut canon);
    counts.extend([canon.len(), canon.is_empty() as u32]);
    c.section(&canon);
    let mut inst = ComponentInstanceSection::new();
    inst.instantiate(0, [("import-func-run", ComponentExportKind::Func, 3), ("t", ComponentExportKind::Type, 1)]);
    inst.export_items([(ext("run", None, None, None), ComponentExportKind::Func, 0), (ext("x", Some("a:b/c"), None, None), ComponentExportKind::Instance, 1)]);
    counts.extend([inst.len(), inst.is_empty() as u32]);
    c.section(&inst);
    let mut exports = ComponentExportSection::new();
    exports.export("wasi:cli/run@0.3.0", ComponentExportKind::Instance, 5, None);
    exports.export(ext("f", None, Some(".0.1"), None), ComponentExportKind::Func, 1, Some(ComponentTypeRef::Func(3)));
    exports.export("t", ComponentExportKind::Type, 2, Some(ComponentTypeRef::Type(TypeBounds::Eq(2))));
    exports.export("m", ComponentExportKind::Module, 0, None);
    exports.export("v", ComponentExportKind::Value, 0, None);
    exports.export("c", ComponentExportKind::Component, 0, None);
    counts.extend([exports.len(), exports.is_empty() as u32]);
    c.section(&exports);
    c.section(&ComponentStartSection { function_index: 2, args: [0u32, 1, 300], results: 1 });
    let mut m = Module::new();
    m.section(&CustomSection { name: Cow::Borrowed("note"), data: Cow::Borrowed(b"abc") });
    c.section(&ModuleSection(&m));
    let mut inner = Component::new();
    inner.section(&CustomSection { name: Cow::Borrowed("inner"), data: Cow::Borrowed(b"") });
    c.section(&NestedComponentSection(&inner));
    let mut n = ComponentNameSection::new();
    n.component("the-component");
    n.core_funcs(&names());
    n.core_tables(&names());
    n.core_memories(&names());
    n.core_globals(&names());
    n.core_tags(&names());
    n.core_types(&names());
    n.core_modules(&names());
    n.core_instances(&names());
    n.funcs(&names());
    n.values(&names());
    n.types(&names());
    n.components(&names());
    n.instances(&names());
    n.raw(9, b"raw");
    n.funcs(&NameMap::new());
    counts.push(n.is_empty() as u32);
    c.section(&n);
    let mut producers = ProducersSection::new();
    let mut f = ProducersField::new();
    f.value("wit-component", "0.261.0");
    f.value("wasm-encoder", "0.261.0");
    producers.field("processed-by", &f);
    producers.field("language", &ProducersField::new());
    c.section(&producers);
    c.section(&RawCustomSection(&[5, 3, b'r', b'a', b'w', 9]));
    c.finish()
}

/// A builder session shaped like the components `wit-component` writes: imported instance
/// types, aliases, core modules, canonical lowers, core instances, a lift, a nested component
/// and exports, with names.
fn case_builder(rets: &mut Vec<u32>) -> Vec<u8> {
    let mut b = ComponentBuilder::default();
    let mut exit = InstanceType::new();
    exit.ty().function().params([("status-code", p(PrimitiveValType::U8))]).result(None);
    exit.export("exit-with-code", ComponentTypeRef::Func(0));
    let ty = b.type_instance(Some("ty-wasi:cli/exit@0.3.0"), &exit);
    rets.push(ty);
    rets.push(b.import("wasi:cli/exit@0.3.0", ComponentTypeRef::Instance(ty)));
    let mut types = InstanceType::new();
    types.ty().defined_type().enum_type(["io", "illegal-byte-sequence", "pipe"]);
    types.export("error-code", ComponentTypeRef::Type(TypeBounds::Eq(0)));
    let ty2 = b.type_instance(Some("ty-wasi:cli/types@0.3.0"), &types);
    rets.push(ty2);
    rets.push(b.import(ext("wasi:cli/types@0.3.0", None, None, None), ComponentTypeRef::Instance(ty2)));
    rets.push(b.alias_export(1, "error-code", ComponentExportKind::Type));
    let mut m = Module::new();
    m.section(&CustomSection { name: Cow::Borrowed("x"), data: Cow::Borrowed(b"y") });
    rets.push(b.core_module(Some("main"), &m));
    rets.push(b.core_module_raw(Some("wit-component-shim-module"), &m.clone().finish()));
    rets.push(b.core_module_raw(None, &Module::new().finish()));
    rets.push(b.core_instantiate(Some("wit-component-shim-instance"), 1, Vec::<(&str, ModuleArg)>::new()));
    rets.push(b.alias(Some("exit-with-code"), Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Func, name: "exit-with-code" }));
    rets.push(b.lower_func(Some("exit-with-code"), 0, []));
    rets.push(b.core_instantiate_exports(Some("wasi:cli/exit@0.3.0"), [("exit-with-code", ExportKind::Func, 0)]));
    let (sty, enc) = b.type_defined(None);
    enc.stream(Some(p(PrimitiveValType::U8)));
    rets.push(sty);
    rets.push(b.stream_new(sty));
    rets.push(b.core_alias_export(Some("wasi:cli/stdout@0.3.0-[stream-write-0]write-via-stream"), 0, "0", ExportKind::Func));
    rets.push(b.stream_drop_writable(sty));
    let (rty, enc) = b.type_defined(Some("result"));
    enc.result(None, Some(ComponentValType::Type(2)));
    rets.push(rty);
    let (fty, enc) = b.type_defined(None);
    enc.future(Some(ComponentValType::Type(rty)));
    rets.push(fty);
    rets.push(b.future_drop_readable(fty));
    rets.push(b.waitable_set_new());
    rets.push(b.waitable_set_drop());
    rets.push(b.waitable_join());
    let (unit, enc) = b.type_defined(None);
    enc.result(None, None);
    rets.push(unit);
    rets.push(b.task_return(Some(ComponentValType::Type(unit)), []));
    rets.push(b.core_instantiate(Some("main"), 0, [("wasi:cli/exit@0.3.0", ModuleArg::Instance(1)), ("$root", ModuleArg::Instance(2))]));
    rets.push(b.core_alias_export(Some("memory"), 3, "memory", ExportKind::Memory));
    rets.push(b.core_alias_export(None, 3, "table", ExportKind::Table));
    rets.push(b.core_alias_export(Some("g"), 3, "g", ExportKind::Global));
    rets.push(b.core_alias_export(Some("t"), 3, "t", ExportKind::Tag));
    rets.push(b.stream_write(sty, [CanonicalOption::Memory(0), CanonicalOption::Async]));
    rets.push(b.future_read(fty, [CanonicalOption::Memory(0), CanonicalOption::Async]));
    rets.push(b.waitable_set_wait(0));
    let (fnty, mut enc) = b.type_function(None);
    enc.async_(true).params(Vec::<(&str, ComponentValType)>::new()).result(Some(ComponentValType::Type(unit)));
    rets.push(fnty);
    rets.push(b.core_alias_export(Some("[async-lift]wasi:cli/run@0.3.0#run"), 3, "[async-lift]wasi:cli/run@0.3.0#run", ExportKind::Func));
    rets.push(b.lift_func(Some("run"), 10, fnty, [CanonicalOption::Async, CanonicalOption::Callback(11)]));
    let mut shim = ComponentBuilder::default();
    let (a, enc) = shim.type_defined(None);
    enc.result(None, None);
    let (f, mut enc) = shim.type_function(None);
    enc.async_(true).params(Vec::<(&str, ComponentValType)>::new()).result(Some(ComponentValType::Type(a)));
    let imp = shim.import("import-func-run", ComponentTypeRef::Func(f));
    let (a2, enc) = shim.type_defined(None);
    enc.result(None, None);
    let (f2, mut enc) = shim.type_function(None);
    enc.async_(true).params(Vec::<(&str, ComponentValType)>::new()).result(Some(ComponentValType::Type(a2)));
    rets.push(shim.export("run", ComponentExportKind::Func, imp, Some(ComponentTypeRef::Func(f2))));
    rets.extend([shim.type_count(), shim.func_count()]);
    rets.push(b.component(Some("wasi:cli/run@0.3.0-shim-component"), shim));
    rets.push(b.instantiate(Some("wasi:cli/run@0.3.0-shim-instance"), 0, [("import-func-run", ComponentExportKind::Func, 1)]));
    rets.push(b.instantiate_exports(Some("bag"), [(ext("run", None, None, None), ComponentExportKind::Func, 1)]));
    rets.push(b.export("wasi:cli/run@0.3.0", ComponentExportKind::Instance, 3, None));
    rets.push(b.export(ext("f", Some("a:b/c"), None, None), ComponentExportKind::Func, 1, None));
    let mut ct = ComponentType::new();
    ct.ty().defined_type().list(p(PrimitiveValType::U8));
    rets.push(b.type_component(Some("ct"), &ct));
    rets.push(b.type_resource(Some("res"), ValType::I32, Some(4)));
    rets.push(b.alias(None, Alias::Outer { kind: ComponentOuterAliasKind::Type, count: 1, index: 0 }));
    rets.push(b.alias(Some("om"), Alias::Outer { kind: ComponentOuterAliasKind::CoreModule, count: 1, index: 0 }));
    rets.push(b.alias(Some("oc"), Alias::Outer { kind: ComponentOuterAliasKind::Component, count: 1, index: 0 }));
    rets.push(b.alias(Some("oct"), Alias::Outer { kind: ComponentOuterAliasKind::CoreType, count: 1, index: 0 }));
    rets.push(b.alias(Some("v"), Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Value, name: "v" }));
    rets.push(b.alias(Some("mod"), Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Module, name: "mod" }));
    rets.push(b.alias(Some("comp"), Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Component, name: "comp" }));
    rets.push(b.alias(Some("inst"), Alias::InstanceExport { instance: 0, kind: ComponentExportKind::Instance, name: "inst" }));
    let (cty, enc) = b.core_type(Some("mt"));
    enc.module(&module_type());
    rets.push(cty);
    let (cty2, enc) = b.core_type(None);
    enc.core().function([ValType::I32], [ValType::I32]);
    rets.push(cty2);
    rets.push(b.import("v", ComponentTypeRef::Value(p(PrimitiveValType::U32))));
    rets.push(b.import("m", ComponentTypeRef::Module(0)));
    rets.push(b.import("c", ComponentTypeRef::Component(0)));
    rets.push(b.import("t", ComponentTypeRef::Type(TypeBounds::SubResource)));
    rets.push(b.import("f", ComponentTypeRef::Func(fnty)));
    rets.push(b.component_raw(Some("raw"), &Component::new().finish()));
    rets.push(b.start(1, vec![0, 1], 2));
    b.custom_section(&CustomSection { name: Cow::Borrowed("note"), data: Cow::Borrowed(b"n") });
    b.raw_custom_section(&[2, 1, b'z']);
    rets.extend([
        b.core_module_count(),
        b.core_func_count(),
        b.core_type_count(),
        b.core_memory_count(),
        b.core_table_count(),
        b.core_instance_count(),
        b.core_tag_count(),
        b.core_global_count(),
        b.func_count(),
        b.instance_count(),
        b.value_count(),
        b.component_count(),
        b.type_count(),
    ]);
    b.append_names();
    b.finish()
}

/// Every intrinsic through the builder, so each records its debug name.
fn case_intrinsics(rets: &mut Vec<u32>) -> Vec<u8> {
    let mut b = ComponentBuilder::default();
    let o = [CanonicalOption::Memory(0)];
    rets.extend([
        b.resource_new(1),
        b.resource_drop(2),
        b.resource_rep(3),
        b.thread_spawn_ref(4),
        b.thread_available_parallelism(),
        b.backpressure_inc(),
        b.backpressure_dec(),
        b.task_return(None, o),
        b.task_cancel(),
        b.context_get(ValType::I32, 0),
        b.context_set(ValType::I32, 12),
        b.subtask_drop(),
        b.subtask_cancel(true),
        b.stream_new(5),
        b.stream_read(5, o),
        b.stream_write(5, o),
        b.stream_forward(5),
        b.stream_cancel_read(5, false),
        b.stream_cancel_write(5, true),
        b.stream_drop_readable(5),
        b.stream_drop_writable(5),
        b.future_new(6),
        b.future_read(6, o),
        b.future_write(6, o),
        b.future_forward(6),
        b.future_cancel_read(6, true),
        b.future_cancel_write(6, false),
        b.future_drop_readable(6),
        b.future_drop_writable(6),
        b.error_context_new(o),
        b.error_context_debug_message(o),
        b.error_context_drop(),
        b.waitable_set_new(),
        b.waitable_set_wait(0),
        b.waitable_set_poll(0),
        b.waitable_set_drop(),
        b.waitable_join(),
        b.thread_index(),
        b.thread_new_indirect(1, 2),
        b.thread_resume_later(),
        b.thread_suspend(),
        b.thread_yield(),
        b.thread_suspend_then_resume(),
        b.thread_yield_then_resume(),
        b.thread_suspend_then_promote(),
        b.thread_yield_then_promote(),
    ]);
    b.append_names();
    b.finish()
}

fn push_hex(s: &mut String, name: &str, doc: &str, bytes: &[u8]) {
    s.push_str(&format!("\n/// `{name}`: {doc}, {} bytes.\npriv fn fixture_{name}() -> str {{\n    let s = \"\"\n", bytes.len()));
    for c in hex(bytes).as_bytes().chunks(96) {
        s.push_str(&format!("    s.push(\"{}\")\n", std::str::from_utf8(c).unwrap()));
    }
    s.push_str("    s\n}\n");
}

fn push_u32s(s: &mut String, name: &str, doc: &str, v: &[u32]) {
    s.push_str(&format!("\n/// {doc}\npriv fn {name}() -> Vec<u32> {{\n    ["));
    let items: Vec<String> = v.iter().map(|x| x.to_string()).collect();
    for (i, chunk) in items.chunks(16).enumerate() {
        s.push_str(if i == 0 { "\n        " } else { ",\n        " });
        s.push_str(&chunk.join(", "));
    }
    s.push_str("\n    ]\n}\n");
}

fn main() {
    let mut s = String::new();
    s.push_str("// Generated by gen/fixtures (`--bin component`) with wasm-encoder 0.261.0: the bytes and\n");
    s.push_str("// counts wasm-encoder gives for each case of component_tests.blood. Do not edit; regenerate.\n");
    s.push_str("namespace bwasm\n");
    let mut counts = Vec::new();
    let types = case_types(&mut counts);
    push_hex(&mut s, "component_types", "the type sections", &types);
    push_u32s(&mut s, "counts_component_types", "The counts `case_types` reads, in order.", &counts);
    let mut counts = Vec::new();
    let sections = case_sections(&mut counts);
    push_hex(&mut s, "component_sections", "the other sections", &sections);
    push_u32s(&mut s, "counts_component_sections", "The counts `case_sections` reads, in order.", &counts);
    let mut rets = Vec::new();
    let builder = case_builder(&mut rets);
    push_hex(&mut s, "component_builder", "a builder session shaped like wit-component's output", &builder);
    push_u32s(&mut s, "rets_component_builder", "The indices the builder answered, in order.", &rets);
    let mut rets = Vec::new();
    let intrinsics = case_intrinsics(&mut rets);
    push_hex(&mut s, "component_intrinsics", "every intrinsic through the builder", &intrinsics);
    push_u32s(&mut s, "rets_component_intrinsics", "The indices the builder answered, in order.", &rets);
    for (name, bytes) in [("types", &types), ("sections", &sections), ("builder", &builder), ("intrinsics", &intrinsics)] {
        let mut v = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all());
        eprintln!("{name}: {} bytes, valid: {:?}", bytes.len(), v.validate_all(bytes).err().map(|e| e.to_string()));
    }
    print!("{s}");
}
