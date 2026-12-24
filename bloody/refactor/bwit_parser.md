# Refactoring notes: wit_parser

Places where a Blood feature would make `pkg/bwit_parser` clearer without changing its output,
left for the refactoring pass because they need restructuring.

- Failure rows instead of error layers. `Error { layers }` mimics `anyhow::Error` with context so
  `{e}`, `{e:#}` and `render_error` print what Rust prints. The parser and resolver already fail
  with `ParseError` / `ResolveError`; a `fails { ParseError, ResolveError, Message }` row on the
  public functions, with context added by the caller, would drop the layer vector.
- The Resolve as a service. `Remap`, `Cloner` and the resolver thread `mut r: Resolve` through
  every call, as Rust threads `&mut Resolve`; a service holding the arenas would leave only the
  per-package maps as parameters.
- Refined ids. `Remap` maps `Vec<Option<TypeId>>` indexed by the unresolved id's index; a typed
  map (`ArenaMap<UnresolvedTypeId, TypeId>`) would keep unresolved and resolved ids apart, which
  Rust does not do either (both are `TypeId`).
- The anonymous-type key. `Resolver.anon_type_def` interns anonymous types by a text rendering of
  their structure (Rust uses a `Key` enum with `Hash`); a derived `Hash` on a key enum would say
  the same with less code.
