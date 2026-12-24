# bwit_component

WebAssembly components built from a core module and a WIT world, as Rust's `wit-component`
0.261 builds them, byte for byte. Pure Blood, no capabilities. Built on
[`bwasm`](../bwasm) (the encoder and reader) and [`bwit_parser`](../bwit_parser) (the WIT data
model, decoding and merging).

```blood
// The world, from WIT text (see bwit_parser).
let resolve = bwit_parser.Resolve.new()
let pkg = resolve.push_str("world.wit", source)?
let world = resolve.select_world([pkg], .Some("my-world"))?

// Embed the world in the core module, then build the component.
let core: Vec<u8> = ...
bwit_component.embed_component_metadata(mut core, resolve, world, .UTF8, true)?
let encoder = bwit_component.ComponentEncoder.new()
encoder.module(core)?
encoder.validate(true)
let component = encoder.encode()?
```

Failures are `bwit_component.Error { message }`.

## API

- `embed_component_metadata(mut bytes, resolve, world, encoding, canonical_names)`: appends a
  `component-type` custom section describing `world` (`wit_component::embed_component_metadata`).
- `encode_metadata(resolve, world, encoding, canonical_names) -> Vec<u8>`: the contents of that
  section (`metadata::encode` without extra producers).
- `ComponentEncoder`: `new()`, `module(bytes)`, `validate(bool)`, `encode() -> Vec<u8>`
  (`wit_component::ComponentEncoder` with its default options).
- `encode_world(resolve, world, canonical_names) -> bwasm.ComponentType`
  (`wit_component::encode_world`).
- `decode_metadata(module) -> (Option<Vec<u8>>, Bindgen)`, `Bindgen`, `Bindgen.merge`,
  `ModuleMetadata`, `EncodingMap` (`wit_component::metadata`).
- `Producers` (`wasm_metadata::Producers`: `empty`, `add`, `merge`, `from_bytes`,
  `raw_custom_section`, `add_to_wasm` for modules), `base_producers()`.
- `StringEncoding` (`UTF8`, `UTF16`, `CompactUTF16`).
- `validate_module` and the `Import` / `Export` classification (`validation.rs`).

### For the Emela Wasm emitter

`crates/emela-codegen-wasm/src/component.rs`'s `wrap(core, optional)` is, in Blood:

```blood
fn wrap(core: [u8], optional: OptionalImports) -> Vec<u8> fails { bwit_component.Error, bwit_parser.Error } {
    let resolve = bwit_parser.Resolve.new()
    for (path, source) in deps() {           // deps/random.wit ... deps/http.wit, in this order
        let _ = resolve.push_str(path, source)?
    }
    let pkg = resolve.push_str("emela.wit", world_source(optional))?
    let name = if optional.service { "service" } else { "emela" }
    let world = resolve.select_world([pkg], .Some(name))?
    let bytes = std.slice.to_vec(core)
    bwit_component.embed_component_metadata(mut bytes, resolve, world, .UTF8, true)?
    let encoder = bwit_component.ComponentEncoder.new()
    encoder.module(bytes)?
    encoder.validate(true)
    encoder.encode()?
}
```

with the WIT sources embedded in the emitter and `world_source` inserting the optional imports
at the `// @optional-imports` marker exactly as `component.rs` does. The error messages to wrap
(`cannot load the vendored WIT ...`, `the core module does not match the command world: ...`)
stay in the emitter.

## What is covered

The path `wit-component` takes for a main module without adapters, with the default options:

- `metadata::encode` / `embed_component_metadata` for any world (`encoding/wit.rs`,
  `encoding/types.rs`), with or without canonical names.
- `ComponentEncoder::module`: the `component-type` sections are decoded (`wit_parser::decoding`
  ported in `bwit_parser`), merged twice into a default `Bindgen` as Rust does, and the
  producers they carry are added to the module.
- `ComponentEncoder::encode` (`validation.rs`, `encoding/world.rs`, `encoding.rs`,
  `encoding/fixup.rs`): legacy name mangling; imported interfaces and world functions; sync and
  `[async-lower]` lowerings; lowerings that need memory or `realloc` go through the shim and
  fixup modules (the module exports its memory); resource drops; every `stream`/`future`
  intrinsic (`new`, `read`, `write`, `cancel-*`, `drop-*`, `forward`); `task.return`
  (direct or through a shim), `task.cancel`, backpressure, `context.get/set`, subtasks,
  waitable sets, error contexts; exported interfaces and world functions, sync or
  `[async-lift]` with callbacks and post-returns, with the shim component that gives an exported
  interface its types; exported resources with destructors; `_initialize`.

Not covered, and refused with a message that says so: adapters and libraries (`adapter`,
`library`, the GC of adapters), `env` and `__main_module__` imports (imported memory, TLS
base), the `cm32p2` (standard32) name mangling, the thread intrinsics, the task hook, merging of
semver-compatible imports and nominal type ids (when they would change anything), duplicate
imports (`ModuleImportMap`), the historical `0x03` metadata format, and the `debug_names`,
`shim_return_call_ref`, `realloc_via_memory_grow`, `import_name_map` and canonical-name options
of the encoder. A `name` section of the input module is copied as it is rather than decoded and
written again as `wasm-metadata` does.

`validate(true)` is accepted, but this encoder does not run a component validator on its output:
its parity tests compare the output with `wit-component`'s, which `wasmparser` validated.

## Tests

`blood test pkg/bwit_component`. The fixtures in `testdata/` come from a Rust program pinned to
`wit-parser`, `wit-component`, `wasm-encoder`, `wasmparser` and `wasm-metadata` 0.261.0 (see
"Regenerating" below), for the 64 combinations of optional imports of the Emela Wasm target
(`p00` to `p63`: environment 1, random 2, system clock 4, monotonic clock 8, filesystem 16,
HTTP service 32):

- `cores/pNN.wasm`: the core module the Emela compiler emits for that combination, minimized to
  what `wit-component` reads (types, imports, memory, exports, and the exported functions with
  `unreachable` bodies) so that the 64 cores stay small. `real-p00.wasm` is one real core.
- `metadata.txt`, `decoded.txt`, `merged.txt`, `components.txt`: per combination, the length and
  SHA-256 of the metadata section, of the JSON of the decoded resolve, of the JSON of the merged
  resolve `ComponentEncoder` works on, and of the component; `components.txt` also has the real
  component of `real-p00.wasm`.
- `metadata-NN.bin`, `decoded-NN.json`, `merged-NN.json`, `component-NN.wasm` in full for 00 and
  63, so that a mismatch shows where it starts.

## Regenerating

The generator is the Cargo project `gen/wit-golden`, pinned to the 0.261.0 crates. It needs the
oracle (an `emela` binary built from commit `cc709495`, `$EMELA_ORACLE`) and a work directory for
the 64 programs and their cores (`$WIT_GOLDEN_WORK`, by default
`~/.cache/bloody-emela/wit-golden`):

```sh
cd gen/wit-golden
cargo gc run --release -- programs            # builds the 64 programs, keeps their cores
cargo gc run --release -- fixtures <repo>/bloody   # writes bwit_parser/testdata and bwit_component/testdata
```

`programs` writes one Emela program per combination, builds it with the oracle
(`emela build --target wasm`), takes the core module out of the component, checks that the core
imports exactly what the combination says, and checks that wrapping the core again gives the
oracle's component. `fixtures` checks the same for the core without its `producers` section (what
the emitter writes) and then minimizes it.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `wit-component` and `wasm-metadata`; their notices are in `NOTICE.md`.
