---
title: Provide an effect from a label with E by L
authors: [somnicattus]
status: draft
issue:
touches:
  [
    glossary.terms,
    module.resolution,
    effect.with,
    effect.label,
    type.rules,
    grammar.decl,
    grammar.expr,
    lsp.code-action,
    diag.list,
  ]
requires: []
related: [named-item-not-by-name, unbound-member-item, handler-value-by-self]
---

# Provide an effect from a label with E by L

## Summary

- A bare label item `L` in `with` (`with AuditLog { audit() }`) is replaced by `E by L` (`with Console by AuditLog { audit() }`), where `E` is the underlying effect of `L`.
- Every `by` item now has the same direction `Provided by Provider`: `L by P` provides `L` using `P`, and `E by L` provides `E` using `L`. Every item without `by` opens one or more handlers (a handler, a layer, or a handler member); no effect or label is written bare in `with`.
- Until 0.30, a bare label item `L` in `with` keeps its meaning and is reported with a deprecation warning (W4202), and the language server offers a quick fix that rewrites `L` to `E by L`. From 0.30, a bare label item in `with` is a compile error (E4205).

## Motivation

### Bare `L` reverses the direction of `by` and hides what is provided

When effect labels were introduced (issue #255), two item forms were added to `with` (`[effect.label]`):

```emel
effect AuditLog of Console
effect DebugLog of Console default

fn report() -> () uses { AuditLog, DebugLog } {
  with AuditLog { audit() } # provides Console; requires AuditLog
  with DebugLog { debug() } # provides Console; requires DebugLog
}

fn main() {
  with SystemConsole, AuditLog by FileLog { report() }
}
```

In `L by P` (`AuditLog by FileLog`, `AuditLog by Console`, `AuditLog by DebugLog`), the left side is the effect being **provided** (`provides = { L }`) and the right side is the **provider** (`requires` comes from `P`).

In `with AuditLog { audit() }`, `AuditLog` appears alone on the left, yet it is the **provider** (`requires = { AuditLog }`), and the effect actually being provided (`Console`) does not appear in the `with` at all:

- Reading `with AuditLog { audit() }` in isolation, a reader cannot tell whether `AuditLog` is a handler, a layer, or a label—nor whether the `with` provides `AuditLog` or requires `AuditLog`.
- To know which effect of `audit()` is satisfied, the reader has to look up the declaration `effect AuditLog of Console`.
- With parameterized effects (`effect Hits of State[Int]`), `with Hits { inc() }` hides that `State[Int]` is being provided to `inc()`.

Writing `E by L` makes both sides explicit and aligns the direction with `L by E`:

| Form | Provides | Requires | Meaning |
|---|---|---|---|
| `L by E` | `{ L }` | `{ E }` | Merge `L` into `E` |
| `E by L` | `{ E }` | `{ L }` | Serve `E` with `L` |
| `L1 by L2` | `{ L1 }` | `{ L2 }` | Serve `L1` with `L2` |
| `L by H` | `{ L }` | `requires(H)` | Serve `L` with handler `H` |
| `L by F.M(...)` / `L by c.M(...)` | `{ L }` | `{ F }` / `{ c }` | Serve `L` with handler member `M` |

In issue #255, `with L by E` was already described as the exact inverse of `with L`. Replacing `L` with `E by L` makes that symmetry visible in the syntax.

### Bare `L` is the only item without `by` that does not open a handler

After `named-item-not-by-name` (#863) and `unbound-member-item` (#895), every other item without `by` in `with` opens one or more handlers (running `init` and `release`):

- `H` / `H(...)` opens a handler.
- `Layer` opens the handlers of a layer.
- `E.M(...)` / `c.M(...)` opens a handler member.

Only `with L` opens no handler, has no `init` or `release`, and cannot be bound to a name (`with x = L` is E4105). It is a pure rewiring of an existing provider, just like `L by E` and `L by L2`.

Removing bare `L` establishes a clean separation:

- **Items without `by`**: open handler(s) (`H`, `Layer`, `E.M(...)`, `c.M(...)`).
- **Items with `by`**: direct an effect or label on the left to a provider on the right (`A by B`).
  - When `B` is a handler or handler member, the item opens it and can be bound (`x = L by H`).
  - When `B` is an effect or label, the item opens no handler and cannot be bound (E4105).

This separation also fits the direction discussed in #904 (opening handlers and layers with parentheses): if opening a handler or layer is written `H()` / `Layer()`, a bare label `with L` would no longer look like a zero-parameter handler, and `with E by L` clearly remains a rewiring without parentheses.

### Simplifying diagnostics and tooling

Today, `E4202` has to explain that `with` accepts "a handler, a layer or a label" (accepting one kind of effect while rejecting ordinary effects), and `E4105` has to describe two separate forms of label items that make no handler (`x = L` and `x = L by P` where `P` is an effect or label). With bare `L` removed, no effect—neither ordinary effect nor label—is ever written bare in `with`, and every rewiring item has the single form `A by B`.

## Proposal

### Syntax

The grammar rules in `[grammar.expr]` already parse `E by L` (including parameterized effects such as `State[Int] by Hits`):

```ebnf
with_item  = [ lower_name "=" ] supply [ "by" by_right ]
by_right   = supply
```

where `supply` accepts `type_ref [ "[" type { "," type } "]" ]`.

The prose restrictions in `[grammar.decl]` and `[grammar.expr]` are updated to note that the type arguments of `supply` MAY also be written on the left of `by` when it names an effect with type parameters (`State[Int] by Hits`).

```emel
effect AuditLog of Console
effect DebugLog of Console default

fn report() -> () uses { AuditLog, DebugLog } {
  with Console by AuditLog { audit() }
  with Console by DebugLog { debug() }
}

fn main() {
  with SystemConsole, AuditLog by FileLog { report() }
}
```

With a parameterized effect:

```emel
effect Hits of State[Int]
effect Misses of State[Int]

fn record(hit: Bool) -> () uses { Hits, Misses } {
  if hit {
    with State[Int] by Hits { inc() }
  } else {
    with State[Int] by Misses { inc() }
  }
}
```

### Meaning

- In `[effect.label]`, the `with` item form `L` is replaced by `E by L`:
  - `E by L`: `E` is a user effect (with its type arguments, if it has type parameters) and `L` is a label whose underlying effect is `E`. Within the body, the provider of `L` serves `E`. Provides `{ E }`; requires `{ L }`.
  - As for `L` today, `E by L` does not create a new handler: it provides the handler that an outer `with` provides for `L` by name (or that of an item without a name initialized earlier in the same `with`) again under the name `E`.
  - As an item without a name that provides `E`, `E by L` participates in precedence among items without a name (`[effect.with]`), can satisfy requirements on `E` of other items in the same `with`, and provides labels of `E` declared `default` (`[effect.label]`). When two items without a name in the same `with` both provide `E` (such as `with Console by AuditLog, Console by DebugLog`, `with SystemConsole, Console by AuditLog`, or `with Console by AuditLog, SystemConsole`), the later item takes precedence by the general rule of `[effect.with]`, as for `with AuditLog, DebugLog` today; E4204 continues to apply only to two `by` items for the same label `L`.
  - `x = E by L` is a compile error (E4105), because it makes no handler (the same rule as `x = L by P` where `P` is an effect or a label).
  - When `E` has type parameters, its type arguments MUST be written (`State[Int] by Hits`); omitting them (`State by Hits`) is E4008, matching `[effect.decl]` and `Hits by State[Int]`.
  - On the left of `by`, when an effect `E` that is not a label is written, the right side MUST be a label whose underlying effect is `E`. Writing a label whose underlying effect is not `E` is E4203. Writing a handler, a handler member, or a non-label effect on the right of `E by ...` is E4202.
  - W4201 applies to `E by L` as it did to `L`: if `E` appears neither in the `R` of the body nor in the requirements of other items in the same `with` (and the `R` of the body has no hidden set), W4201 is reported.
- Deprecation of bare `L`:
  - Until 0.30, a bare label item `L` in `with` (`with AuditLog { ... }`) is deprecated: it keeps its meaning (the same as `E by L`) and is reported with W4202.
  - From 0.30, a bare label item `L` in `with` is a compile error (E4205).

### Typing rules

In `[type.rules]`, the prose referring to label items changes from `(`L`, `L by P`)` to `(`E by L`, `L by P`)`. The typing of `with E by L { e }` is identical to the previous `with L { e }`:

- `provides`: `{ E }` (plus any `default` labels of `E` not explicitly provided by `by` in the same `with`)
- `requires`: `{ L }`
- `E` of init: `{}`

### Tools

- `[fmt]`: `emela fmt` cannot rewrite bare `L` to `E by L`, because formatting is purely syntactic and does not resolve whether `L` is a label or what its underlying effect `E` is.
- `[lsp.code-action]`: the language server offers a quick fix for W4202 and E4205 that replaces the bare label item as written (preserving any module qualifier, e.g. `Log.AuditLog`) with `E by L`, where `E` is the underlying effect of `L` (with its type arguments, if any), qualified with an already imported module if needed. No fix is offered when `E` cannot be written in the current module.

## Diagnostics

- [ ] **W4202** (new): until 0.30, a bare label item `L` written in `with` (`[effect.label]`). At `L`. The item keeps its meaning. Message: ``bare label `AuditLog` in `with` is deprecated``, with ``= help: write `Console by AuditLog` `` (substituting the underlying effect `E` with its type arguments if any, e.g. `State[Int] by Hits`). The language server offers the rewrite as a quick fix (`[lsp.code-action]`).
- [ ] **E4205** (new): from 0.30, a bare label item `L` written in `with` (`[effect.label]`). At `L`. Message: ``label `AuditLog` cannot be written alone in `with` ``, with ``= help: write `Console by AuditLog` ``. The language server offers the rewrite as a quick fix.
- [ ] **E4104**: the case of arguments written for something that takes none is updated from "a handler whose init takes no parameters (including `H()`), a layer, or a label" to "a handler whose init takes no parameters (including `H()`), a layer, or an effect (including a label)", covering `Console(1) by AuditLog`, `Console by AuditLog(1)`, and `AuditLog by Console(1)`.
- [ ] **E4202**: updated for the removal of bare `L` and the addition of `E by L`.
  - Writing a non-label effect bare in `with` (`with Console { ... }`) stays E4202, with the message updated from `` `with` takes a handler, a layer or a label`` to `` `with` takes a handler, a layer, a handler member, or `by` ``, and the help updated to ``= help: list a handler of `Console`, or write `Console by L` with a label `effect L of Console` ``.
  - Writing `E by P` where `E` is a non-label effect and `P` is not a label (a handler, a handler member, or a non-label effect, such as `Console by SystemConsole` or `Console by Console`) is E4202, with a message stating that the right side of `E by ...` MUST be a label (e.g. ``only a label can be plugged into effect `Console` with `by`, found handler `SystemConsole` ``).
- [ ] **E4203**: extended to cover `E by L` where `L` is a label whose underlying effect is not `E` (e.g. ``label `AuditLog` stands for `Console`, not `Clock` ``, or ``label `Hits` stands for `State[Int]`, not `State[String]` ``).
- [ ] **E4105**: the case of a bound label item that makes no handler covers `x = E by L` and `x = L by P` (where `P` is an effect or label), with help naming `E` for `E by L` and `L` for `L by P`. Until 0.30, `x = L` stays E4105 (alongside W4202); from 0.30, bare `L` is E4205.
- [ ] **W4201**: updated to cover `E by L` and `L by P` (and bare `L` until 0.30).

## Compatibility

- Adding `E by L` is backwards-compatible: `E by L` was previously E4202.
- Removing bare `L` is a breaking change for any program that writes `with L { ... }`. Following `docs/release.md` (and `handler-value-by-self` #907, `match-guard-where` #953), `E by L` and the deprecation warning W4202 can land in a patch release (0.29.x), with bare `L` becoming a compile error (E4205) in 0.30.
- Footprint in this repository (checked on `main`):
  - `crates/emela-core/lib` (bundled core and std), `examples/`, and `tests/`: **0** uses of effect labels.
  - Compiler tests (`crates/emela-types`, `crates/emela-driver`, `crates/emela-lsp`, `crates/emela-codegen-c/tests/programs`) and `spec/`: all existing uses of `with L` are in tests of `[effect.label]` and in the specification examples, and can be updated in the implementation PR (keeping dedicated tests for W4202).

## Implementation

- `emela-syntax`: no change needed; `with_item` already parses `supply "by" by_right` where `supply` accepts `type_ref [ "[" type { "," type } "]" ]`.
- `emela-resolve`: `WithItem.ty_args` in `crates/emela-resolve/src/resolve/lower/exprs.rs` already lowers type arguments written on the left `supply` of `with_item`; update its doc comment and change the `Expected::Label` expectation on the left of `by` to `Expected::Effect` so E2106 reports that an effect or label is expected there.
- `emela-types`:
  - `crates/emela-types/src/decl/layer.rs`:
    - In `with_entries`: handle `item.by` when `def` is a non-label effect (`!is_label(program, def)`): resolve the left effect tag (with type arguments, reporting E4008 / E3101 if missing or wrong) and check that `item.by` resolves to a label `L` whose `label_base(L)` matches that tag; emit an `Entry` with `supplier: Supplier::Effect(Tag::new(by))` and `effect: left_tag`.
    - In `check_with_items`:
      - Allow non-label `def` when `item.by.is_some()` and validate that `by` is a label whose underlying effect equals `def` (reporting E4202 / E4203 otherwise).
      - Report W4202 (then E4205 in 0.30) when `is_label(program, def)` and `item.by.is_none()`.
      - Extend `unmade_label_item` so `x = E by L` reports E4105.
  - `crates/emela-types/src/body/effects.rs`: `unused_label_providers` already checks `matches!(entry.supplier, Supplier::Effect(_))`, so W4201 applies to `E by L` automatically; verify the label name shown in the diagnostic.
- `emela-core`: no IR or codegen change needed, because `with_entries` produces the exact same `Entry { supplier: Supplier::Effect(L), effect: E, ... }` that bare `L` produced.
- `emela-lsp`: add a quick fix for W4202 / E4205 in `crates/emela-lsp` that replaces `L` with `E by L`.
- `emela-driver`: render W4202 / E4205 and the updated messages of E4202 / E4203.

## Alternatives

- **Keep bare `L` alongside `E by L`**: avoids breaking `with L`, but leaves two ways to write the same thing and keeps the ambiguity of bare `with L` (which looks like opening a handler while actually rewiring an effect). Emela avoids keeping two spellings for the same construct (`match-guard-where`, `handler-value-by-self`).
- **Allow `E by H` (a handler or handler member on the right of `E by ...`)**:
  - For a single-effect handler (`with Console by SystemConsole`), this is redundant with `with SystemConsole`.
  - For a multi-effect handler (`handler SystemTx: Query + Execute`), `with Query by SystemTx` would narrow the provided effects to `Query` alone. That is a separate feature (selective provision from a multi-effect handler) with its own questions (e.g., interaction with `x = Query by SystemTx` and overriding) and is not needed to replace bare `L`.
- **Allow `E by E` (an effect plugged into itself)**: was considered and rejected in `named-item-not-by-name` (#863) because it had no clear meaning once named items stopped providing effects by name.
- **Allow omitting type arguments on `E` in `E by L` (`State by Hits`)**: would infer `[Int]` from `Hits`, but everywhere else in Emela (`use State[Int]`, `uses { State[Int] }`, `Hits by State[Int]`), omitting type arguments of an effect is E4008. Keeping E4008 avoids an exception to `[effect.decl]`.
- **Use a different keyword or syntax (e.g., `with L as E` or `with E = L`)**: `as` is reserved for future `import` aliases and reverses the order compared to `L by E`; `=` is already used for named items (`with x = H`). Reusing `by` in `E by L` introduces no new keyword and matches `L by E` directly.

## Prior art

- **Explicit effect adapters / label lifting and unlifting**: effect systems with nominal or named effect labels (such as polysemy's `tag` / `untag`, Frank's adaptors, and Helium's label coercions) distinguish the direction between an underlying effect and a label explicitly at the handler or adapter site. Emela's `L by E` (merging) and `E by L` (serving `E` from `L`) express both directions with the same `Provided by Provider` form.

## Open questions

## Decision
