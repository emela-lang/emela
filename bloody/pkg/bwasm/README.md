# bwasm

A WebAssembly binary library for Blood: an encoder that writes modules and components, a reader
that parses modules and components into data, and a validator. Pure Blood, `caps: []`.

The encoder writes the same bytes as Rust's `wasm-encoder` 0.261 for the same sequence of calls,
and the reader and the validator report the same errors at the same offsets as `wasmparser` 0.261.
A program ported from those crates keeps its output byte for byte.

## Encoder

```blood
let m = bwasm.Module.new()
let types = bwasm.TypeSection.new()
types.function([.I32, .I32], [.I32])
m.section(types)
let funcs = bwasm.FunctionSection.new()
funcs.function(0)
m.section(funcs)
let exports = bwasm.ExportSection.new()
exports.export("add", .Func, 0)
m.section(exports)
let code = bwasm.CodeSection.new()
let f = bwasm.Function.new([])
f.sink.local_get(0)
f.sink.local_get(1)
f.sink.i32_add()
f.sink.end()
code.function(f)
m.section(code)
let bytes = m.finish()
```

- `bwasm.Module`: `new`, `section(s)` for any `bwasm.Section`, `finish() -> Vec<u8>`.
- Sections: `TypeSection` (`function`, `func_type`), `ImportSection` (`import`, `imports` with
  the compact encodings), `FunctionSection`, `TableSection` (`table`, `table_with_init`),
  `MemorySection`, `TagSection`, `GlobalSection`, `ExportSection`, `StartSection`,
  `ElementSection` (`active`, `passive`, `declared`, `segment`), `DataCountSection`,
  `CodeSection` (`function`, `raw`), `DataSection` (`active`, `passive`, `segment`),
  `CustomSection`, `RawCustomSection`, `RawSection`.
- `bwasm.Function.new(locals)` / `new_with_locals_types(types)`; its `sink` takes instructions.
- `bwasm.Sink`: one method per instruction, named as in `wasm-encoder`'s `InstructionSink`
  (`i32_const`, `br_table`, `call_indirect(table, type)`, `if_`, `loop_`, `else_`, `return_`,
  `memory_copy(dst, src)`, ...), plus `instruction(ins)` for a `bwasm.Instruction` value and
  `raw(bytes)`. A sink of its own (`Sink.new()`) assembles code to splice in later.
- `bwasm.ConstExpr`: `i32_const`, `i64_const`, `f32_const`, `f64_const`, `global_get`,
  `ref_null`, `ref_func`, `extended`, `raw` and the `with_*` builders.
- Types: `ValType`, `RefType` (`FUNCREF`, `EXTERNREF`), `HeapType`, `BlockType`, `MemArg`,
  `TableType`, `MemoryType`, `GlobalType`, `TagType`, `EntityType`, `ExportKind`, `FuncType`.
- `bwasm.leb`: the LEB128 writers.

## Component encoder

The component encoder writes the same bytes as `wasm-encoder` 0.261's `component` module.

```blood
let b = bwasm.ComponentBuilder.new()
let exit = bwasm.InstanceType.new()
exit.function(bwasm.ComponentFuncType { params: [("status-code", .Primitive(.U8))] })
exit.export(bwasm.ComponentExternName.new("exit-with-code"), .Func(0))
let ty = b.type_instance(.Some("ty-wasi:cli/exit@0.3.0"), exit)
let inst = b.import(bwasm.ComponentExternName.new("wasi:cli/exit@0.3.0"), .Instance(ty))
let f = b.alias_export(inst, "exit-with-code", .Func)
let core = b.lower_func(.Some("exit-with-code"), f, [])
let exports = b.core_instantiate_exports(.Some("wasi:cli/exit@0.3.0"), [("exit-with-code", .Func, core)])
let main = b.core_module_raw(.Some("main"), module_bytes)
b.core_instantiate(.Some("main"), main, [("wasi:cli/exit@0.3.0", .Instance(exports))])
b.append_names()
let bytes = b.finish()
```

- `bwasm.Component`: `new`, `section(s)` for any `bwasm.Section` (component sections, custom,
  raw and producers sections), `view_of`, `finish`.
- `bwasm.ComponentBuilder`: the methods of `wasm-encoder`'s `ComponentBuilder` with the same
  names, arguments and answers (`core_module`, `core_module_raw`, `core_instantiate`,
  `core_instantiate_exports`, `core_alias_export`, `alias`, `alias_export`, `lower_func`,
  `lift_func`, `import`, `export`, `type_instance`, `type_component`, `type_defined`,
  `type_function`, `type_resource`, `component`, `component_raw`, `instantiate`,
  `instantiate_exports`, `start`, every canonical intrinsic (`resource_new`, `task_return`,
  `stream_write`, `waitable_set_wait`, `thread_yield`, ...), `custom_section`,
  `raw_custom_section`, the `*_count` accessors, `append_names`, `finish`). Debug names are
  `Option<str>`. `core_type(..)` becomes `core_type_module` and `core_type_function`, and
  `canonical(c)` adds any intrinsic given as a `bwasm.Canon`.
- Where `wasm-encoder` hands out a borrowing encoder, Blood takes a value:
  `bwasm.ComponentDefinedType` (one variant per `ComponentDefinedTypeEncoder` method),
  `bwasm.ComponentFuncType { async_, params, result }` and `bwasm.Canon` (one variant per
  `CanonicalFunctionSection` method). `ComponentType`, `InstanceType` and `ComponentTypeSection`
  take them through `defined_type`, `function`, `component`, `instance` and `resource`;
  `ComponentType` and `InstanceType` also have `core_module_type`, `core_function_type`,
  `alias`, `export` (and `ComponentType.import`) and the `*_count` accessors.
- Sections: `ComponentTypeSection`, `CoreTypeSection` (with `ModuleType`),
  `ComponentImportSection`, `ComponentExportSection`, `ComponentAliasSection`, `InstanceSection`,
  `ComponentInstanceSection`, `CanonicalFunctionSection` (`lift`, `lower`, `canon`),
  `ModuleSection`, `NestedComponentSection`, `ComponentStartSection`, `ComponentNameSection`
  (with `NameMap`) and `ProducersSection` (with `ProducersField`).
- Values: `ComponentValType`, `PrimitiveValType`, `ComponentTypeRef`, `TypeBounds`,
  `ComponentExternName` (with the 0.261 options `implements`, `version_suffix` and
  `external_id`; `ComponentExternName.new(name)` for a plain name), `ComponentExportKind`,
  `ComponentOuterAliasKind`, `Alias`, `ModuleArg`, `CanonicalOption`.
- Core types inside components cover module types and function types; GC types are not
  encoded.

## Reader

```blood
let b = bwasm.read.parse(bytes)?          // bwasm.read.Binary: .Module(m) or .Component(c)
let m = bwasm.read.parse_module(bytes)?   // bwasm.read.Module
for imp in m.import_list() { ... }
for ins in m.code[0].code.instructions { ... }
let again = m.encode()                    // the same bytes for a binary wasm-encoder wrote
```

A `bwasm.read.Module` holds every section as data: `types`, `imports`, `functions`, `tables`,
`memories`, `tags`, `globals`, `exports`, `start`, `elements`, `data_count`, `code` (locals and
`bwasm.Instruction`s with the offset of each), `data`, `customs`, and `sections` (the order of the
sections). A component keeps its core modules and nested components parsed and its other sections
as bytes (`Component.core_modules()` lists the modules). The reader checks what `wasmparser`'s
`Parser` checks: the header, section order, the function and code counts and the data count.

## Validator

```blood
bwasm.validate(bytes)?           // a module, or every core module of a component
bwasm.validate_module(m)?
```

Failures are `bwasm.Error { offset, message }`; `e.to_text()` prints
`message (at offset 0x..)` as `wasmparser` does.

## Features

Covered by the encoder, the reader and the validator: the MVP, mutable globals, sign extension,
non-trapping float-to-int conversion, multi-value, bulk memory, reference types (`funcref`,
`externref`, `(ref func)`, `(ref extern)`, `ref.func`), multi-memory, 64-bit memories and tables,
shared memories (without atomics), extended constant expressions, tail calls and the compact
import encoding.

Not covered: SIMD, threads' atomic instructions, exception handling (tags are encoded and read,
but the validator rejects them), GC types and instructions, typed function references beyond
`ref.func`, stack switching, wide arithmetic, custom page sizes, and reading or validating the
component model's own sections (the reader keeps them as bytes; the encoder writes them). The
validator never accepts a module that uses one of these: it reports that it does not support it.

One difference from `wasmparser` remains: the reader parses the whole binary before validation,
so in a binary with a parse error after a validation error the parse error is reported.

## Tests

`blood test pkg/bwasm`. The expected bytes and messages in `fixtures_tests.blood` come from
`wasm-encoder` and `wasmparser` 0.261 through `gen/fixtures` (a Rust program):

- every encoder case is built with the same calls in Rust and in Blood and compared byte for byte;
- every fixture, and a component, is parsed and encoded again, byte for byte;
- parser cases (30 broken binaries) and validator cases (81 modules, valid and invalid) must give `wasmparser`'s exact
  message and offset.

`component_tests.blood` builds four components with the same calls as
`gen/fixtures/src/bin/component.rs` and compares the bytes and every index and count the encoder
answers with `component_fixtures_tests.blood`: every defined type, function type, resource,
instance and component type; every section built directly, every canonical function and option;
a builder session shaped like the components `wit-component` writes (with names and a nested
component); every intrinsic through the builder. The reader reads each of them back byte for
byte.

`leb_tests.blood` adds properties over drawn values: every LEB128 number reads back as itself from
the bytes the writer gives (and `var_u32` fails above 2^32), `size_u32` is the length `push_u32`
writes, and a drawn sequence of instructions with LEB128 immediates decodes to itself.

`gen/opcodes.py` holds the opcode table; it writes `instruction.blood`, `sink.blood`,
`decode.blood`, `check_tables.blood` and the body of the every-instruction case for both
languages. To regenerate everything:

```sh
python3 gen/opcodes.py
cd gen/fixtures && cargo run --release > ../../fixtures_tests.blood
cargo run --release --bin component > ../../component_fixtures_tests.blood
```

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `wasm-encoder` and `wasmparser`; their notices are in `NOTICE.md`.
