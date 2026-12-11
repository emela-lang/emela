---
title: A label is not a capability type
authors: [somnicattus]
status: draft
issue:
touches:
  [
    effect.use,
    effect.with,
    effect.label,
    trait.builtin,
    lsp.code-action,
    diag.list,
  ]
requires: []
related: [named-item-not-by-name, capability-identity, effect-alias]
---

# A label is not a capability type

## Summary

- A label has no capabilities. A label (`effect L of E`) cannot be written in a capability type: `use L` and `use L + F` are removed. A label stays what it is for: a name under which an effect is provided by name (`uses { L }`, `x <- L`, `L by P`, `L`, `L.M(...)`), and none of these change.
- As a result, a named label item that makes a handler (`x = L by H`, `x = L by E.M(...)`, `x = L by c.M(...)`) loses its meaning. A named item provides nothing by name (`named-item-not-by-name`, #863), so the only thing that `L by` did there was to make x a capability of L. Without it, the item is written `x = H`, `x = E.M(...)` or `x = c.M(...)`, and x is a capability of the effect that the handler implements. The label items that make no handler are already E4105, so neither `L` nor `L by P` can be bound. `x = L.M(...)`, which opens a handler member through L and gives a capability of the effects of M, is unchanged.
- Until 0.30, both forms keep their meaning and are reported with a deprecation warning (W4202), and the language server offers quick fixes that rewrite them. From 0.30, `use L` is E4205 and a bound label item is E4105.

## Motivation

### A label is a name for provision by name, and a capability is a value

A label is a name under which an effect is provided by name (`[effect.label]`). Code written with `uses { AuditLog }` does not choose its handler: it gets the provider that the caller plugs into AuditLog, separately from the provider of Console. The name is the only thing that tells the two providers apart, so the label is needed there.

A capability chooses its handler by value. Its handler is the one passed, and type checking tells capabilities apart by identity (`capability-identity`, #732): in `with a = PrimaryDb { with b = ReplicaDb { copy(a, b) } }`, a and b both have the type `use Db`, and they are still different capabilities in types and in R. A capability needs no name to reach its handler.

### All that `use L` does is split the type of a handler

Since `named-item-not-by-name` (#863), a named item makes a capability and provides nothing by name. A named label item that makes a handler (`side = Side by ReplicaDb`) therefore provides nothing under the label either. It makes the same handler as `side = ReplicaDb`, and the only thing that `Side by` changes is the type of x: `use Side` instead of `use Db`.

A capability of L and a capability of E cannot be passed for each other (`[effect.use]`: a capability can be passed to `use F1 + ... + Fm` only when every Fi is one of its effects, and L and E are different effects). The same handler gets two types that do not fit together:

```emel
effect Db {
  fn name() -> String
}

effect Side of Db

handler ReplicaDb: Db {
  fn name() { "replica" }
}

fn show(db: use Db) -> String { db.name() }

fn show_side(side: use Side) -> String { side.name() }

fn main() {
  with side = Side by ReplicaDb {
    _ = dbg(show_side(side))
    _ = dbg(show(side)) # E4403: expected `use Db`, found `use Side`
  }
  with r = ReplicaDb {
    _ = dbg(show_side(r)) # E4403: expected `use Side`, found `use Db`
  }
}
```

Both errors are what the compiler (0.29.0) reports. Every function written for `use Db` refuses `side`, although `side` is ReplicaDb, and a function written for `use Side` accepts only capabilities made by the form `x = Side by ...`. Writing `side = ReplicaDb` avoids the split, and then nothing is left of what `Side by` did.

### A role is told apart by a type that holds the capability

What a capability type of a label does give is a role checked at calls: `fn copy(from: use Primary, to: use Replica)` refuses swapped arguments, and `fn copy(from: use Db, to: use Db)` does not. Capability identity does not do this: it tells the capabilities apart in types and in R, but a parameter of type `use Db` accepts any of them.

A type that holds the capability gives the same check without splitting the type of the capability:

```emel
type Primary(db: use Db)

type Replica(db: use Db)

fn copy(from: Primary, to: Replica) -> String { "#{from.db.name()} -> #{to.db.name()}" }
```

Passing `Replica(db: r)` for `from` is E3001 (0.29.0). The field `from.db` is still a capability of Db, so it can be passed to every function written for `use Db`. In both forms, the code that makes the value decides the role (`x = Primary by PgDb`, `Primary(db: p)`); the difference is that the role belongs to the type that holds the capability, not to the capability.

### `use L` has few sources, and loses one in 0.30

A value of type `use L` comes from two places: a named label item that makes a handler, and `use L` written as an expression. The expression is deprecated (W4401) and is a compile error from 0.30 (`[effect.use]`). The standard library, the examples and the book use neither; only tests of the compiler do.

## Proposal

### Syntax

No change. `use L` remains a `type` in `[grammar.type]`, and `x = L by P` remains a `with_item` in `[grammar.expr]`; the restrictions are on their meaning.

### Meaning

In `[effect.use]`:

- E in `use E` is an effect, with its type arguments. A label has no capabilities, so it is not written as E (E4205, `[effect.label]`).
- `x <- E` keeps accepting a label: an effect alias is not a value, and refers to the provider by name.

In `[effect.label]`:

- A label has no capabilities. A label is a name under which an effect is provided by name. A handler that serves L is a handler of E, and the item that binds it (`x = H`, `x = E.M(arguments)`, `x = c.M(arguments)`) gives a capability of E.
- So L cannot be written in a capability type, alone or with other effects (`use L`, `use L + F`). It is E4205.
- An operation called through an effect alias of L (`x <- L`) is an operation of E served by the provider of L, and calling it adds L to R. This is how the operations of L were described before through `use L`; the meaning is unchanged.
- `c.M(arguments)` on `c: use L` is removed with `use L`. `L.M(arguments)` and `x = L.M(arguments)` are unchanged: they open M of the handler that provides L by name, and x is a capability of the effects of M.

In `[effect.with]`:

- A label item `L` or `L by P` cannot be bound (E4105). A named item binds x to the capability of the item and provides nothing by name, and a label has no capability. The label items that make no handler (`x = L`, `x = L by E`, `x = L by L2`) are E4105 already. A label item that makes a handler (`x = L by H`, `x = L by E.M(arguments)`, `x = L by c.M(arguments)`) joins them.
- To bind the handler, the item is written without the label: `x = FileLog`, `x = Files.Open(p)`, `x = fs.Open(p)`. x is a capability of the effect that the handler implements. This form makes the same handler and runs the same init and release.
- To use the label in the body, the item is written without a name and the body declares an effect alias, as for the label items that make no handler today (`with AuditLog by Console { audit <- AuditLog; ... }`).
- The items that can be bound are a handler (`x = H`) and an item that opens a handler member (`x = E.M(...)`, `x = c.M(...)`, `x = L.M(...)`).

In `[trait.builtin]`: Capability is satisfied only by `use E` where E is an effect.

### Transition

The forms removed are stable, so the change follows `docs/release.md`: a deprecation in a patch release, and the removal in the next minor.

- Until 0.30, `use L` written in a type and `x = L by P` where P makes a handler keep the meaning they have in 0.29, and each is reported with W4202. A capability of L stays incompatible with `use E` in both directions (E4403). `use L` written as an expression is reported with W4401 only, as now.
- From 0.30, `use L` is E4205, and `x = L by P` is E4105 for every P.
- Until 0.30, while bound label items that make a handler remain, E4204 does not count them (as now), and W4201 does not apply to them (they are W4202).

### Typing rules

No change to `[type.rules]`. Its rows speak of label items (`L`, `L by P`) without a name; with this proposal, every such item is one.

## Diagnostics

- [ ] **E4205** (new): a label in a capability type, from 0.30. At L. The help is ``= help: write `use Console`; `AuditLog` is a label of `Console`, and a label has no capabilities``, with the underlying effect and its type arguments (`use State[Int]` for `effect Hits of State[Int]`). The message is ``label `AuditLog` cannot be used as a capability type``.
- [ ] **W4202** (new): until 0.30, a label in a capability type (E4205 from 0.30), or a bound label item that makes a handler (E4105 from 0.30). The helps are that of E4205 and that of E4105 below. The messages are ``label `AuditLog` in a capability type is deprecated`` and ``binding label item `Side by ReplicaDb` to a name is deprecated``.
- [ ] **E4105**: extended to every bound `L by P`. For `x = L by P` where P makes a handler (from 0.30), the help is ``= help: write `side = ReplicaDb` without `Side by`; a label has no capabilities`` (with the name of the item, the label and P), and the message is ``label item `Side by ReplicaDb` cannot be bound to a name: a label has no capabilities``. The other label items keep their help and message.
- [ ] **E4204**: the note that named items do not count says that they are E4105, or W4202 until 0.30 when they make a handler.
- [ ] **W4201**: the note on named label items says that they are E4105, or W4202 until 0.30.
- [ ] Quick fixes for W4202 in `[lsp.code-action]`: replace L in a capability type with its underlying effect (removing L with its `+` when the underlying effect is already in the type), and remove `L by` from a bound label item.

## Compatibility

Programs that write `use L` in a type, or bind a label item that makes a handler, get W4202 in the patch release that implements this proposal and stop compiling in 0.30.

- The standard library, the examples and the book use neither form. Only tests of the compiler do (`bound_items_not_by_name.emel` and `member_items_without_a_name.emel` of `emela-codegen-c`, and tests of `emela-types` and `emela-driver`).
- Each program is rewritten mechanically, and the quick fixes do it: `use L` becomes `use E`, and `x = L by P` becomes `x = P`. The rewritten program makes the same handlers and calls the same operations. A capability that was of L becomes a capability of E, which every function written for `use E` now accepts.
- After 0.30, the capability types of labels and the bound label items no longer exist, so nothing that compiles changes meaning.

## Implementation

- `emela-resolve`: report a label written as the effect of a capability type (`use L`), as W4202 until 0.30 and E4205 from 0.30. `use L` written as an expression stays W4401.
- `emela-types`: in the check of the items of `with` (`body/with.rs`), report a bound `L by P` where P makes a handler as W4202, and from 0.30 as E4105 with the new help. From 0.30, remove the capability type of a label (`c.M(...)` on `c: use L`, Capability for `use L`).
- `emela-driver`: render E4205, W4202 and the new help of E4105, and register the codes.
- `emela-lsp`: the two quick fixes for W4202.
- Tests: rewrite the tests that bind label items or write `use L` into the forms above, and keep one test of each deprecated form for W4202 until 0.30.

## Alternatives

- **Let a capability of L be passed as `use E`**: removes half of the split, by a subtyping rule between capability types. A capability of E is still refused by `use L`, and the label of a bound item still provides nothing by name. The rule exists only for a form whose label does nothing.
- **Keep `use L` to check roles in signatures (`fn copy(from: use Primary, to: use Replica)`)**: a type that holds the capability checks the same roles (`type Primary(db: use Db)`, Motivation), and its field still fits every function written for `use E`. Keeping `use L` keeps the split for a check that does not need it.
- **Remove `use L` and keep `x = L by H`, typing x as `use E`**: x would be the same capability as with `x = H`, and the label would be written but do nothing. Two forms for one meaning.
- **Remove only the bound label items, and keep `use L`**: from 0.30, no value has the type `use L`, since the expression `use L` is removed too.

## Prior art

- Capability-passing effect systems, in which a handler is passed as a value and the effect it handles is part of its type, distinguish two handlers of the same effect by the value, not by renaming the effect. Lexically scoped (named) handlers in the effect systems literature take the same approach. Effect renaming (labels, tags) appears in systems where operations are resolved by name, which is where Emela keeps its labels.

## Open questions

## Decision
