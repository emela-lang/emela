# Refactoring candidates: emela/lir (opt-heap group)

- `opt.rc.region` / `opt.rc.statement` return `Option<Ends>` where `.None` means "not a pair" and
  is propagated with `?` through the recursive walk. A `fails { NotPaired }` row would say that it
  is an early exit of the proof, not an absent value, and leave `Ends` as the plain answer.
- `opt.borrow_signature.insert_borrow_signature` asserts `m.stage == .StateMachines`; a
  `requires` contract would blame the caller and document the precondition in the signature. The
  same for the `Stage.RefCounted` precondition of `opt.rc.run` and `opt.dce.run` (which the Rust
  code only states in comments).
- The tentative signatures (`Map<FnId, Vec<bool>>` in `opt.borrow_signature`) must stay parallel
  to each function's `params`; Rust resizes them by hand. A refined type over the pair (or a
  `requires sig.len() == f.params.len()` on `write_signatures`) would state it.
- `opt.switch.normalize_cases` produces the canonical case list (keys sorted and distinct, cases
  ordered by their least key, no key in two cases) that the backends and `variant_keys` /
  `variant_span` / `is_dense` rely on. A refined `CanonicalCases` type (`where` that invariant)
  would let those helpers and the backends require it instead of trusting the pass order.
- `opt.dce.collect` and `opt.reuse.uses_of` count variable reads with the same match over
  statements and terminators (one over the sequences, one over the arena); a shared helper with a
  closure parameter would remove the duplication (not Blood-specific).
