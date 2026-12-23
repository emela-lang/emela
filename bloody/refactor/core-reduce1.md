# Refactoring candidates: emela/core, reduce1 (ζ, β, η, constant folding, algebra)

- Every pass threads `mut stats: RuleStats` through its whole walk, beside `mut m: Module` (and a
  `*_child` helper per walk forwards both). A counter service (`needs { RuleCounter }` with
  `applied()` / `deopt()`, provided once in each pass's entry) would drop the parameter from every
  recursive function and make clear that one pass fills one counter.
- `fold.fold_unsigned` takes the width as a bare `u32` that must be 8, 32 or 64
  (`unsigned_lit` falls back to `UInt64` for any other value). A refined
  `type Width = u32 where self == 8 || self == 32 || self == 64`, or a `@derive(Copy)` enum, would
  state the rule the Rust code keeps by passing a constructor.
- β's `expand` and ζ's `reduce_let` assume the shape their callers checked (`fits`, the `Let`
  match) and `assert false` otherwise. A `requires` on `expand` (the `let` binds a lambda and
  `fits` holds) would put the precondition on the function instead of in its arms.
- The size checks of the contracts (`size(after) < size(before)` in η and algebra, `<=` for ζ's
  copy, `<` for its dead binding) are `assert`s after the rewrite; they are what an `ensures` on
  `reduction` / `law` / `reduce_let` says.
- The constant folder's arithmetic is a law: for every pair of literals, the folded literal is the
  wrapped result (and `Div`/`Rem` by zero is a deopt). The Rust tests state it by example; a
  property test over random `i32`/`i64`/`u8`/`u32`/`u64` pairs (against `wrapping_*` and the
  minimum-by-minus-one rule) would state it for all of them.
- β's `beta_call` returns a copy of the call it finds (Rust returns a reference), and `fits` and
  `expand` each search for it. Returning the path to the call, or the argument count, flags and
  sizes `fits` needs, would avoid the copy.
