# Blood friction: emela/lir (opt-analysis group)

What got in the way while porting `opt/analysis/*`, `opt/escape.rs`, `opt/devirt.rs` and
`opt/closure_sra.rs`. Each entry has a minimal example and the workaround used.

## A `for` does not walk a `view Vec` that `Map.get_view` gives

```blood
let m: Map<SeqId, Vec<VarId>> = Map.new()
if m.get_view(id) is .Some(vars) {
    for v in vars { .. }      // type_mismatch: found `view std.Vec<VarId>`; a `for` walks an array, ...
}
```

Workaround: an index loop (`for i in 0..vars.len() { .. vars[i] .. }`), or `get_cloned` when a
copy is cheap.

## `Vec.retain` on an element reached through `for x in mut` or `v[i]` is refused

```blood
for seq in mut f.seqs {
    seq.stmts.retain({ s => !dead.contains(s) })   // block_expand: a mut argument that is not a place cannot be expanded yet
}
f.seqs[i].stmts.retain({ s => !dead.contains(s) }) // the same
```

Workaround: collect the kept items into a new `Vec` and assign it (`seq.stmts = kept`).

## No `Any`, no associated types: a type-erased cache has no direct form

The Rust `opt::analysis` has a trait `Analysis { type Output; const ID; fn analyze }` and a
`Cache` of `Box<dyn Any>` read back with `get::<T>()` (a miss for another type). Blood traits have
no associated types and there is no `Any`. Workaround: a closed enum `Cached` with one variant per
analysis output; `get` returns `Option<view Cached>` and the caller matches the variant it expects
(a value of another variant is the miss). The trait's dispatch is `AnalysisId.analyze(id, m)`.
The Rust cache tests store `u32`/`u64`; the port stores escape sets whose size stands for the
number.

## A struct cannot keep an optional view beside its mutable state

The Rust escape walk holds `calls: Calls<'a>` where `Calls::Summaries(&'a ParameterSummary)`
borrows the summaries, next to the escaping set it writes. Following `friction/lir.md`, the walk is
split into a `@derive(Copy)` struct of views (`Cx { f, summaries, calls, follow_results }`) and
the written state (`Walk { escaping, aggregates }`) passed as `mut w`; `Calls` lost its payload
and the summaries are always a view (an empty map for the SRA rule, which does not read them).

## `blood check` does not refuse a `@skip`ped test body; `blood lint` does

A skipped test calling `(0..n).any(..)` (`Range` has no `any`) passed `blood check emela/lir`
and was refused by `blood lint` on the file. Run both.
