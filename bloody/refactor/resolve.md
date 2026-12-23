# Refactoring notes: emela/resolve

Places where a Blood feature that Rust lacks would make the port clearer without changing its
output. Already used while porting: the file system is the service `SourceFs` with the layers
`Os` and `Memory` (the Rust `&dyn SourceFs` argument), and the test of the real-file-system layer
runs over `std.sys.MemFs` instead of a temporary directory.

- `resolve.blood`, `Resolver.diagnostics`: a diagnostics service (`needs { Diagnostics }`) instead
  of a vector on the resolver. Two places report and then rewrite what was reported
  (`diagnostic_count` and an index loop over `diagnostics[count..]`): `rejoin_error` turns a
  `WrongKind` into `RejoinNotError`, and `type_as_init` into `TypeAsLoopInit`. A wrapping layer
  (`layer Diagnostics.Rejoin: Diagnostics needs { Diagnostics }`) provided around the lookup
  would say that the lookup's errors are reported in the rejoin's words, at the place it happens.
- `resolve/lower.blood`, the scope stacks: `push_scope`/`pop_scope`, `type_params`/
  `pop_type_params` and `enter_region`/restoring `r#region` must pair up on every path. A
  `linear struct` returned by the push and consumed by the pop would make the compiler check
  it; Rust relies on the code's shape.
- `resolve/lower.blood`, `Lower.reset`: the per-item state is reset field by field before each
  item. A separate `ItemState` value created per item (or a service provided per item) would
  make "nothing leaks from one item to the next" structural.
- `resolve.blood`, `ModuleScope.names` and `Resolver.prelude`: a `Vec` of three maps indexed by
  `Ns.index()`. A fixed array `[fxmap.FxMap<str, Entry<DefId>>; 3]`, or a refined index
  (`type NsIndex = u64 where self < 3`), would state the length the indexing relies on.
- `resolve.blood` and `hir.blood`, chains of `let .Some(x) = ... else { return .None }`
  (`check_fn_field_names`, `twin_of`, `Program.impl_fn`, `Program.label_base`): a helper with
  `fails { NotFound }` and `?`, caught once, reads as the Rust `?` on `Option` does.
- `resolve/lower/exprs.blood`, `Lower.prepend_to_block`, `set_local_kind`, `set_def_flags`: an
  arena element is changed by copying it out and writing it back (`at_view(..).to_owned()`,
  `set_at`). `Arena.update_at` with a closure would change it in place; it was not used because
  a closure that also writes a captured local is refused (`friction/resolve.md`).
- `hir.blood`, the ids: `DefId`, `LocalId`, ... are `u32` wrappers checked only by the arena's
  bounds. A refinement tied to the arena's length is not expressible, but `requires
  i <= std.u32.MAX_U64` on `from_index` would state the narrowing.
- `suggest.blood`: the laws of the edit distance (zero exactly for equal strings, symmetry, the
  triangle inequality) and of `best_match` (never the name itself, within a third of its
  length) are stated by example in Rust; property tests (`verify`) would state them.
- `path.blood`: `compare` and `same` agree with `components` by construction; a property test
  that `compare(a, b) == Equal` exactly when `components(a) == components(b)`, and that
  `strip_prefix(join(a, b), a) == b` for relative `b`, would pin the Rust semantics.
- `hir.blood`, `I128`: a property test that `int_literal_value("$n") == from_i64(n)` and that
  `"${I128}"` round-trips through `int_literal_value` for any `i64`.
- `hir.blood`, `BinaryOp.name` and `UnaryOp.name`: hand-written because `@derive(Show)` qualifies
  variants (`BinaryOp.Add`); a derive option for the bare variant name would remove them (the
  syntax port hit the same with `SyntaxKind`).
