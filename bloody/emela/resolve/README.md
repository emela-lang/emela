# emela.resolve

The port of `crates/emela-resolve`: module loading, imports, name resolution, pub / opaque, and
naming-rule checks. The result is the HIR ([[emela.resolve.hir.Program]]), a tree in which every
name points to its definition; type inference (`emela.types`), lowering (`emela.core`), the
language server and the driver read only this.

```blood
let collected = provide { emela.resolve.SourceFs.Os } {
    emela.resolve.collect_modules("$project/src")
}
let modules = collected.map
let parses: emela.resolve.ArenaMap<emela.resolve.ModuleId, emela.syntax.Parse> = emela.resolve.ArenaMap.new()
let imports: emela.resolve.ArenaMap<emela.resolve.ModuleId, Vec<emela.resolve.Import>> = emela.resolve.ArenaMap.new()
for id in modules.ids() {
    let parse = emela.syntax.parse(std.sys.Fs.read_text(modules.file(id))?)
    imports.insert(id, emela.resolve.imports(parse))
    parses.insert(id, parse)
}
let graph = emela.resolve.build_import_graph(modules, imports)
let resolved = emela.resolve.resolve(modules, parses, emela.resolve.no_builtins())
emela.resolve.dump_module(resolved.program, modules, modules.ids()[0])
```

## Differences from the Rust API

The observable output (diagnostics, their order, suggestions, the HIR dump) is the Rust
crate's, byte for byte. The shape of the API follows Blood:

- Syntax trees are passed as [[emela.syntax.Parse]] (the Rust code passes `ast::SourceFile`,
  whose rowan nodes keep the tree alive). `resolve` takes `ArenaMap<ModuleId, Parse>`;
  `imports` takes a `Parse`.
- Functions that return a pair in Rust return a struct: `collect_modules` → `Collected { map,
  diagnostics }`, `build_import_graph` → `BuiltGraph { graph, diagnostics }`, `resolve` →
  `Resolved { program, diagnostics }`, `ModuleMap.add_package` → `AddedPackage { id,
  diagnostics }`, `ModuleMap.add_core` → `AddedCore { id, shadowed }`.
- The file system is the service [[emela.resolve.SourceFs]] (one op, `read_dir`) instead of a
  `&dyn SourceFs` argument. `SourceFs.Os` lists real directories (it needs `std.sys.Fs`, and
  classifies a symlink by what it points to), `SourceFs.Memory(MemoryFs.new(files))` an
  in-memory file list. The driver's `Shallow` listing and the language server's overlay become
  layers of their own (`layer SourceFs.Shallow: SourceFs needs { SourceFs }`).
  `collect_modules`, `ModuleMap.add_test_root` and `ModuleMap.add_package` need it.
- The built-in modules are a [[emela.resolve.BuiltinTable]] (the Rust `BuiltinModules` trait had
  two implementations, the empty `NoBuiltins` and the table); [[emela.resolve.no_builtins]] is
  the empty table.
- Paths are `str` with `/`. [[emela.resolve.path]] holds the parts of `std::path` the crate
  relies on: `components`, `join`, `compare` (Rust's component-wise order, which the module map,
  the in-memory file list and the order of diagnostics depend on), `same`, `strip_prefix`,
  `file_name`, `file_stem`, `extension`. Windows paths are not handled.
- `PackageId` is a plain `u64` (Blood has no type alias).
- `int_literal_value` returns [[emela.resolve.hir.I128]] (`hi: i64`, `lo: u64`; its derived order
  is the numeric order), since Blood has no `i128`. `I128.from_i64`, `from_u64`, `to_i64`,
  `to_u64`, `neg`, `Show`.
- `ArenaMap<Id, V>` (la-arena's) is [[emela.resolve.ArenaMap]]: `insert`, `get` (a copy),
  `get_view`, `contains`, `ids` (in index order), `len`. There is no `remove` yet (see
  `friction/resolve.md`).
- `UNSIGNED_INT_MODULES` is the function `unsigned_int_modules()`, `hir::HOST_EFFECTS` is
  `hir.host_effects()`.

## The public API the later stages use

Everything below is `pub`; the namespaces are `emela.resolve` and `emela.resolve.hir`.

- Modules: `ModuleId` (`index`, `from_index`, `FxHash`), `ModuleName` (`new`, `single`,
  `parse`, `segments`, `segment`, `len`, `last`, `is_single`, `prefixed`, `child`, `Show`,
  `FxHash`), `ModuleData { name, file }`, `ModuleMap` (`new`, `lookup`, `lookup_from`,
  `is_test_only`, `is_test`, `data`, `name`, `file`, `ids`, `len`, `is_empty`, `add_core`,
  `is_core`, `add_test_root`, `add_package`, `package_of`, `package_id_of`, `package`,
  `allow_external`, `is_dependency`, `set_dependencies`, `set_dev_dependencies`,
  `set_features`, `has_feature`), `Package { name, root, external_allowed, local_names() }`,
  `DirEntry`, `MemoryFs`, `SourceFs`, `SourceFsError`, `collect_modules`, `EXTENSION`.
- Imports: `Import { path, range }`, `ImportEdge { target, range }`, `ImportGraph` (`imports`,
  `order`), `build_import_graph`, `imports`.
- Resolution: `resolve`, `Resolved`, `BuiltinKind`, `BuiltinTable` (`new`, `module`,
  `functions`, `modules`, `lookup`, `names`), `no_builtins`, `dump_module`,
  `string_attr(t, node, name)`, `string_attr_value(t, annotation)`.
- Names and constants: `to_type_name`, `is_type_name`, `NameError`, `best_match`,
  `experimental_feature`, `PRELUDE`, `STD`, `OPTION_ERROR_OPERATORS`, `UNSIGNED_INT`,
  `unsigned_int_modules`.
- Diagnostics: `Diagnostic { file, range, kind }` (`Show` is the message), `DiagnosticKind`
  (`is_warning`, `message`), `Expected` (`describe`), `NotTail`, `DeprecatedRewrite`,
  `shown_path`.
- HIR (`emela.resolve.hir`): the ids `DefId`, `LocalId`, `ExprId`, `PatId`, `TypeId` (`index`,
  `from_index`, `std.arena.Ordinal`, `FxHash` for the first three), `Span`, `DefModule`,
  `DefKind` (`describe`), `DefData`, `LocalKind`, `LocalData`, `Res`, `NameRef`, `RefTarget`,
  `TypeRef`, `TypeKind`, `ErrorSet`, `EffectSet`, `EffectRef`, `Pat`, `PatKind`, `PatArg`,
  `ListRest`, `Label`, `Literal`, `I128`, `int_literal_value`, `Expr`, `ExprKind`, `BinaryOp`
  and `UnaryOp` (`name`, their Rust `Debug`), `StrPart`, `WithItem` (`supplier`,
  `supplier_args`, `supplier_ty_args`, `supplier_span`, `supplier_label`, `supplier_cap`),
  `SupplyArgs`, `Arg`, `Block`, `Stmt`, `LocalFn`, `Arm`, `Param`, `FnSig`, `TypeParam`,
  `FieldDef`, `Fields`, the items (`FnItem`, `EntryAttr`, `ExternalAttr`, `TypeItem`,
  `EnumItem`, `CtorItem`, `ErrorItem`, `ConstItem`, `EffectItem`, `LabelOf`, `OpItem`,
  `MemberItem`, `HandlerItem`, `HandlerOp`, `LayerItem`, `LayerMember`, `TraitItem`,
  `ImplItem`, `ImplFn`, `Item`), `ModuleItems`, `EntryExport`, `Prelude`.
- `Program` has the Rust fields (`defs`, `locals`, `exprs`, `pats`, `types` are
  `std.arena.Arena`s; `items`, `modules`, `member_labels`, `alias_uses`, `twin_handlers`,
  `externals` are `ArenaMap`s; `prelude`, `refs`, `entry_exports`) and the Rust queries:
  `def`, `local`, `expr`, `pat`, `ty` (views), `item` (`Option<view Item>`), `twin_handler`,
  `external_effect`, `external_module`, `is_external_effect`, `is_provided_by_host`,
  `core_def`, `option_missing`, `prelude_def`, `is_host_effect`, `impl_fn`, `label_base`,
  `child_exprs`, `effect_ops`, `effect_members`, `effect_member`, `outermost_handler`.
  `Program.new()` is the empty program; `emela.types` adds `entry_exports` to it.

The internals of resolution are in `emela.resolve.resolver` (`Resolver`, `Lower`, `Ns`,
`DotLeft`, ...). They are `pub` only because Blood keeps a private companion function in its
own file; nothing outside this package should use them.

## Hash map order

Where the Rust crate iterates an `FxHashMap` and the order reaches the output (the candidates
of a "did you mean", the Prelude names a core `Prelude` replaces, the names of a Pome's modules),
the port uses `fxmap.FxMap`, which iterates in the order of Rust's `HashMap` with rustc-hash's
`FxHasher`. Keys hash as their Rust `Hash` impls do (`ModuleName` as its `Vec<SmolStr>`, the ids
as their `u32`). Maps that are only looked up are `std.Map`; `IndexMap`s are `std.Map`, which
keeps insertion order.

## Tests

```sh
blood test emela/resolve
```

The 108 Rust tests are ported under their Rust names, the snapshot tests read the crate's
`.snap` files in place. `oracle/compare.py` compares the diagnostics of the stages up to name
resolution with the oracle `emela check` over every `.emel` file of the repository and every
project (see the script's docstring); `oracle/oracle_tests.blood` is its Blood side and does
nothing unless the script sets its environment.
