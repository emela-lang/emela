# bwit_parser

WIT (WebAssembly Interface Types) packages parsed and resolved as Rust's `wit-parser` 0.261 does:
the same data model (a `Resolve` of arenas indexed by typed ids), the same order of every table,
and the same error messages and rendering. Pure Blood, no FFI.

```blood
let r = bwit_parser.Resolve.new()
let _ = r.push_str("deps/cli.wit", cli_wit)?          // dependencies first
let pkg = r.push_str("world.wit", world_wit)?
let world = r.select_world([pkg], .Some("command"))?
for i in 0..r.worlds.at_view(world).imports.len() { ... }
let json = r.to_json()                                // serde_json::to_string_pretty(&resolve)
```

## API

- Data model (`types.blood`): `Resolve` (`worlds`, `interfaces`, `types`, `packages`,
  `package_names`, `features`, `all_features`, `source_map`), `Package`, `PackageName`, `World`,
  `WorldKey`, `WorldItem`, `Interface`, `TypeDef`, `TypeDefKind`, `TypeOwner`, `Type`, `Handle`,
  `Record`/`Field`, `Flags`/`Flag`, `Tuple`, `Variant`/`Case`, `Enum`/`EnumCase`, `ResultType`
  (Rust's `Result_`), `Function`, `FunctionKind`, `Param`, `Docs`, `Stability`, `Span`, and the
  ids `WorldId`, `InterfaceId`, `TypeId`, `PackageId`. `IndexMap`/`IndexSet` keep insertion order
  (`index_map.blood`); `Version` is a semantic version (`version.blood`).
- Adding packages: `r.push_str(path, contents)`; `r.push_path(path)`, `r.push_dir(dir)` (the
  `*.wit` files of `dir` plus `dir/deps/`), `r.push_file(path)` (these need `std.sys.Fs`);
  `r.push_group(group)`, `r.push_groups(main, deps)`, `r.push(unresolved, span_offset)`, with
  `SourceMap.new()`, `map.push_str(path, contents)`, `SourceMap.parse_group(map)`.
- Choosing a world: `r.select_world(main_packages, name)` with a kebab name, a fully qualified
  `ns:pkg/world[@version]`, or `.None`.
- Queries: `id_of`, `id_of_name`, `canonicalized_id_of`, `canonicalized_id_of_name`,
  `name_world_key`, `name_canonicalized_world_key`, `type_interface_dep`,
  `interface_direct_deps`, `package_direct_deps`, `topological_packages`, `include_stability`,
  `PackageName.version_compat_track(_string)`, `split_canonical_version`.
- Dump: `r.to_json()` writes exactly what `serde_json::to_string_pretty(&resolve)` writes with
  `wit-parser`'s `serde` feature; `r.to_json_value()` gives the `Json` value.
- Errors: `Error` is a chain of layers like an `anyhow::Error` with context: `e.to_text()` is
  `{e}`, `e.to_text_alternate()` is `{e:#}`, and `r.render_error(e)` is `Resolve::render_error`
  (the message with the source line and a marker). The layers are `ParseError`, `ResolveError`
  and plain messages.
- Lower layers: `Tokenizer` and `Token` (the lexer), `validate_id`, `parse_use_path`, the syntax
  tree in `bwit_parser.ast`, `Resolver` and `UnresolvedPackage(Group)`, `toposort`,
  `ComponentName`/`NameScope` (strong uniqueness of names), `Cloner`.

The component-model side added by `bwit_component`'s needs (see their files): `abi.blood`
(flat types and wasm signatures), `live.blood` (`LiveTypes`), `resolve_names.blood`,
`component_types.blood` (reading component type sections), `decoding.blood` (`decode_world`) and
`merge.blood` (`Resolve.merge`, `merge_worlds`).

## Coverage

Ported from `wit-parser` 0.261: `ast/lex.rs`, `ast.rs` (packages, nested `package x { }`,
interfaces, worlds, `use`, `include ... with`, every type including maps, fixed-length lists,
futures, streams and handles, resource methods, statics and constructors, `async`, getters and
setters, `@since`/`@unstable`/`@deprecated`/`@external-id`, docs), `ast/resolve.rs`,
`ast/toposort.rs`, `ast/error.rs`, `resolve/error.rs`, `resolve/clone.rs`, and from
`resolve/mod.rs` and `resolve/fs.rs`: package sorting, `Remap::append` with feature gates,
foreign dependencies, includes and world elaboration, `select_world` and the queries above.

Not ported: reading encoded packages (`.wasm`/`.wat` in `push_path`), `importize`/`exportize`,
`merge_world_imports_based_on_semver`, `wasm_import_name`/`wasm_export_name`, nominal type ids,
`sizealign`, `ItemName`, `PackageSources`. Outside ASCII, the lexer uses Unicode
`Alphabetic`/`Alphanumeric` where Rust uses `XID_Start`/`XID_Continue`. Interface, dependency, URL
and hash component names compare by their exact text in strong-uniqueness checks (WIT text never
produces them there).

## Tests

`blood test pkg/bwit_parser` (21 tests):

- `emela_worlds_tests.blood`: the vendored WASI 0.3 WIT in `testdata/wit` with 64 world
  variants (optional imports of environment, random, clocks, file system; command or HTTP
  service). For each, the selected world and the SHA-256 of the JSON dump equal `wit-parser`'s
  (`testdata/resolve.txt`), and the largest is compared in full (`testdata/resolve-63.json`).
- `ui_tests.blood`: `wit-parser`'s `tests/ui` suite in `testdata/ui`: 61 single files and 15
  directories that resolve to the expected JSON, and 161 files and 22 directories in
  `parse-fail` whose rendered error must match (`kinds-of-deps` is left out: it needs decoding).
  The files are copied from the crate (Apache-2.0 WITH LLVM-exception or MIT, see the licenses in
  `testdata/ui`).
- `resolve_tests.blood`: the `select_world*` tests of `resolve/mod.rs` and the exact messages
  of `select_world` and `push_str` failures; `toposort_tests.blood` and `lex_tests.blood`: the
  unit tests of `ast/toposort.rs` and `ast/lex.rs`.

`testdata/wit`, `resolve.txt` and `resolve-63.json` are written by a Rust program pinned to
`wit-parser` 0.261 (`fixtures` subcommand of the golden harness kept outside the repository,
`~/.cache/bloody-emela/wit-golden`: `cargo run --release -- fixtures <bloody dir>`); the WIT
files are vendored from wasmtime's p3 WIT (Apache-2.0 WITH LLVM-exception, `testdata/wit/LICENSE`).
