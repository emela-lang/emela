# Refactoring notes: wasm

Places where a Blood feature would make `pkg/wasm` clearer without changing its output, left for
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
