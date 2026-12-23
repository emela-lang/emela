# Refactoring notes: wasm

Places where a Blood feature would make `pkg/bwasm` clearer without changing its output, left for
the refactoring pass because they need restructuring.

- Index types. Type, function, table, memory, global, element and data indices are bare `u32`
  everywhere (`Ctx.funcs: Vec<u32>`, `Instruction.Call(u32)`, ...). Distinct refined types
  (`type FuncIdx = u32`, ...) would stop a table index from being passed as a type index, as in
  `call_indirect(table, type)` whose argument order differs from its encoding. It touches every
  public signature, so it waits for the pass.
- LEB128 ranges. `read.var_unsigned(bits)` / `var_signed(bits)` take the width as a number;
  `bits: u64 where self == 32 || self == 33 || self == 64` (or three functions over one refined
  width type) would state the allowed widths. `MemArg.align` could be `u32 where self < 64`, the
  reader's own limit.
- Cursor invariant. `read.Cursor { pos, end }` relies on `pos <= end`; a refined struct or
  `requires c.pos <= c.end` on the readers would make the bounds checks in `byte`/`ensure`
  provable instead of repeated.
- The validator's state. `check.Ctx` is threaded through every call as a parameter; a service
  (`needs { check.Module }`) would carry the module's resources and the declared function
  references, and `check.Checker` would carry only the stacks.
- Property tests. Round trip (`parse(encode(m)) == m`) and "every encoder fixture validates the
  same as wasmparser" are now fixed cases; a `verify` property over generated instruction
  sequences would cover the LEB128 encoders and the decoder more broadly.

## Refactoring pass (end of M1)

Applied:

- `699e92e7`: the private readers `read.var_unsigned` and `read.var_signed` state their allowed
  widths as `requires bits == 32 || bits == 64` and `requires bits == 32 || bits == 33 || bits ==
  64`. A micro-benchmark that parses the fixtures 20,000 times showed no measurable difference.
- `31be12db`: `leb_tests.blood`, five `std.Tape` property tests: unsigned and signed LEB128 read
  back as written (through `var_u64`, `var_u32`, `var_i64`, `var_i32`, `var_s33` within their
  ranges), `var_u32` fails at offset 4 past 2^32, `size_u32` equals what `push_u32` writes, and a
  random instruction sequence (LEB immediates, `br_table`, memargs with a memory index, block
  types, `memory.init`, `table.copy`) decodes to itself after encoding. A mutation of
  `leb.push_u64` fails four of them.

Rejected:

- `Cursor` with `pos <= end`: a struct cannot be refined, and a `requires` on the public readers
  would turn today's end-of-file error for a hand-built `Cursor` into a trap, a change of
  behaviour; the bounds checks against `data.len()` would stay.
- The validator's `Ctx` as a service: the public `check.op`, `check.const_expr`, `check.body` and
  `check.is_subtype` take it, it is mutated during checking, and the change would touch about 40
  functions on the hottest path for little gain over an explicit parameter.
- Round trips over whole generated modules and agreement with `wasmparser`: the latter needs the
  Rust oracle, which `blood test` cannot run; the instruction-level round trip covers the encoder
  and decoder.

Cross-package proposals:

- Distinct index types (`FuncIdx`, `TypeIdx`, `TableIdx`, `MemIdx`, `GlobalIdx`, `ElemIdx`,
  `DataIdx`) in `Instruction`, the `Sink` methods, `read.Module`, `EntityType` and `check.Ctx`.
  Changes every public signature; nothing in `bloody/emela` uses those types yet. Worth it only if
  the checker keeps two refinements of `u32` apart, which is not established.
- `MemArg.align: u32 where self < 64`: `MemArg` has public fields, so callers building one with a
  computed alignment would have to wrap it. No user in `bloody/emela`.

Pre-existing, unchanged: `check.const_expr` does not reject operators after the final `end` (as
`check.body` does), so a hand-built `[End, Drop]` traps on an empty control stack. The reader
never produces such an expression; fixing it would change behaviour.
