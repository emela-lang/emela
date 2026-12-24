# Refactoring notes: emela/codegen_wasm

Places where a Blood feature would make the port clearer, left for the pass after the port.

- Function and type indices (`Builder.defs`, `fn_index`, `rt`, `table_funcs`) are plain `u32`s; a
  `FuncIdx`/`TypeIdx`/`TableIdx` of `bwasm` (see `refactor/bwasm.md`) would keep a type index out
  of a `call`.
- Static addresses (`alloc_static`, `string_literal`, `desc`) could be a refined type
  `StaticAddr = u32 where self >= STATIC_START && self % 8 == 0`, which `alloc_static` asserts
  today.
- The runtime's local numbers (`const TMP: u32 = 2` in each body) are indices past the parameters
  that only a comment checks against `locals(name)`; a per-function table of named locals would
  derive both.
- `Builder.pending` and `CoreOutput.pending` are port scaffolding; remove them when the port is
  complete.
