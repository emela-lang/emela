---
title: Labels have no capabilities, and a named item takes no item with `by`
authors: [somnicattus]
status: draft
issue:
touches: [effect.use, effect.with, effect.label, trait.builtin, grammar.expr, lsp.code-action, diag.list]
requires: [effect-by-label]
related: [named-item-not-by-name, capability-identity, handler-member-gaps, unbound-member-item]
---

# Labels have no capabilities, and a named item takes no item with `by`

## Summary

- A label has no capabilities. A label (`effect L of E`) cannot be written in a capability type: `use L` and `use L + F` are compile errors (E4206).
- A named item takes a supply on the right of `=`, and never an item with `by`: `x = E by L` and `x = L by P` are not with items, whatever P is. `x = L by H`, `x = L by E.M(...)` and `x = L by c.M(...)` join `x = E by L`, `x = L by E` and `x = L by L2`, which are already E4105 after `effect-by-label` (#1001). To bind the handler, the item is written without the label (`x = H`, `x = E.M(...)`, `x = c.M(...)`), and x is a capability of the effect that the handler implements.
- This proposal builds on `effect-by-label` (#1001), which replaces the bare label item `L` with `E by L`. Every label item is then an item with `by`, and E4105 states one rule with no exception: a named item binds what a supply opens, and an item with `by` is never on the right of `=`. The grammar shows it: `with_item = lower_name "=" supply | supply [ "by" by_right ]`.
- Until 0.30, both forms keep their meaning and are reported with a deprecation warning (W4203). The language server offers quick fixes that rewrite them. From 0.30, they are E4206 and E4105.

## Motivation

### A label splits one handler into two capability types

Since `named-item-not-by-name` (#863), a named item makes a capability and provides nothing by name. A named label item that makes a handler (`side = Side by ReplicaDb`) therefore provides nothing under the label either. The label changes only the type of x: x is a capability of `Side` (`use Side`), not of `Db`.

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

Both errors are what the compiler (0.29.0) reports. Every function written for `use Db` refuses `side`, although `side` is ReplicaDb, and a function written for `use Side` accepts only capabilities made by the form `x = Side by ...`.

### The label of a bound item has nothing to do

A label is a name under which an effect is provided by name (`[effect.label]`): code written with `uses { AuditLog }` gets the provider that the caller plugs into AuditLog, separately from Console. A capability does not need a name to tell its handler apart. Its handler is the one passed, and type checking tells capabilities apart by identity (`capability-identity`, #732): in `with a = PrimaryDb { with b = ReplicaDb { copy(a, b) } }`, a and b both have the type `use Db`, and they are still different capabilities in types and in R. A label on a capability adds no distinction that the capability does not already have. It only adds the split above.

A capability type of a label has only one source besides the named label items: `use L` written as an expression, which is deprecated (W4401) and is a compile error from 0.30 (`[effect.use]`). With the named label items gone, `use L` in 0.30 would be a type that no value has. It is removed with them.

### E4105 has an exception

With `effect-by-label` (#1001), E4105 rejects binding the label items that make no handler (`x = E by L`, `x = L by E`, `x = L by L2`, and the bare `x = L` until 0.30), and allows binding the ones that make a handler (`x = L by H`, `x = L by E.M(...)`, `x = L by c.M(...)`). Whether `x = L by P` is valid depends on what P is, and the reason is the capability of L that the second group makes.

When a named item takes only a supply on the right of `=`, the rule has no exception: a supply that opens a handler (`H`, `E.M(...)`, `c.M(...)`, `L.M(...)`) can be bound, and an item with `by` is never on the right of `=`. Since `effect-by-label` (#1001) leaves no label item without `by`, this covers every label item. A new form of item with `by` (such as `E by c` and `L by c`, proposed in #1002) falls under the same rule without adding a case to E4105.

## Proposal

### Syntax

In `[grammar.expr]`, a named item takes a supply on the right of `=`, and an item with `by` has no name:

```ebnf
with_item  = lower_name "=" supply                                    (* a named item; 8.3 *)
           | supply [ "by" by_right ]                                 (* by is in 8.9 *)
by_right   = supply
```

Before, `with_item = [ lower_name "=" ] supply [ "by" by_right ]` read `x = L by P` as a name bound to the item `L by P` (and `x = E by L` likewise). A `by` after a named item is still read, to report E4105 with its help (and W4203 until 0.30). `use L` remains a `type` in `[grammar.type]`; the restriction on it is on its meaning.

### Meaning

In `[effect.label]`:

- A label has no capabilities. A handler that serves L is a handler of E, and the item that binds it (`x = H`, `x = E.M(arguments)`) gives a capability of E.
- L cannot be written in a capability type, alone or with other effects (`use L`, `use L + F`). It is E4206.
- `c.M(arguments)` on `c: use L` is removed, since no such c exists. `L.M(arguments)` and `x = L.M(arguments)` are unchanged: they open M of the handler that provides L by name, and x is a capability of the effects of M.
- An operation called through an effect alias of L (`x <- L`) is an operation of E served by the provider of L, and adds L to R. This is how the operations of L were described before through `use L`; the meaning is unchanged.

In `[effect.with]`:

- A named item takes a supply on the right of `=`, and never an item with `by` (E4105): `x = E by L` and `x = L by P` cannot be written, whatever P is. Until 0.30, the bare label item that `effect-by-label` deprecates cannot be bound either (`x = L`, E4105).
- When P makes a handler (a handler, or an item that opens a handler member), the item is written without the label to bind that handler: `x = FileLog`, `x = Files.Open(p)`, `x = fs.Open(p)`. x is then a capability of the effect that the handler implements. This form makes the same handler, runs the same init and release, and also provides nothing by name.
- To use the label in the body, the item is written without a name and the body declares an effect alias, as for the label items that make no handler today (`with AuditLog by Console { audit <- AuditLog; ... }`).
- The items that can be bound are the items that open a handler: a handler (`x = H`) and a handler member (`x = E.M(...)`, `x = c.M(...)`, `x = L.M(...)`).

In `[effect.use]`: E in `use E` is an effect with its type arguments; a label is not.

In `[trait.builtin]`: Capability is satisfied only by `use E` where E is an effect.

### Transition

The forms removed are stable, so the change follows `docs/release.md`: a deprecation in a patch release, and the removal in the next minor.

- Until 0.30, `use L` written in a type and `x = L by P` where P makes a handler keep the meaning they have in 0.29, and each is reported with W4203. A capability of L stays incompatible with `use E` in both directions (E4403).
- From 0.30, `use L` is E4206 and `x = L by P` is E4105 for every P.
- While named label items remain, E4204 does not count them (as now), and W4201 does not apply to them (they are W4203).

### Typing rules

No change to `[type.rules]`. Its rows already speak of label items without a name; with this proposal, every label item is one.

## Diagnostics

- [ ] **E4105**: extended to every named item with `by` on the right of `=`. For `x = L by P` where P makes a handler, the help is ``= help: write `side = ReplicaDb` without `Side by`; a label has no capabilities``, and the message ``label item `Side by ReplicaDb` cannot be bound to a name: a label has no capabilities``. The other label items keep their help. From 0.30 for the newly covered items.
- [ ] **E4206** (new): a label in a capability type, from 0.30. The help is ``= help: write `use Console`; `AuditLog` is a label of `Console`, and a label has no capabilities``, with the underlying effect and its type arguments (`use State[Int]` for `effect Hits of State[Int]`). The message is ``label `AuditLog` cannot be used as a capability type``.
- [ ] **W4203** (new): until 0.30, the two forms above. The helps are those of E4206 and E4105. The messages are ``label `AuditLog` in a capability type is deprecated`` and ``binding label item `Side by ReplicaDb` to a name is deprecated``.
- [ ] **E4204**: the note that named items do not count says that they are deprecated (W4203), and E4105 from 0.30.
- [ ] Quick fixes for W4203 in `[lsp.code-action]`: replace L in a capability type with its underlying effect (removing L with its `+` when the underlying effect is already in the type), and remove `L by` from a bound label item.

## Compatibility

Programs that write `use L` in a type, or bind a label item that makes a handler, get W4203 in the patch release that implements this proposal and stop compiling in 0.30.

- The standard library, the examples and the book use neither form. Only tests of the compiler do (`bound_items_not_by_name.emel`, `handler_member.emel`, and tests of `emela-types` and `emela-driver` for bound label items).
- Each program is rewritten mechanically, and the quick fixes do it: `use L` becomes `use E`, and `x = L by P` becomes `x = P`. The rewritten program makes the same handlers and calls the same operations. A capability that was of L becomes a capability of E, which every function written for `use E` now accepts.
- After 0.30, the capability types of labels and the bound label items no longer exist, so nothing that compiles changes meaning.

## Implementation

- `emela-resolve`: report a label written as the effect of a capability type (`use L`), as W4203 until 0.30 and E4206 from 0.30.
- `emela-types`: in the check of the items of `with` (`body/with.rs`, `decl/layer.rs`), report a bound `L by P` where P makes a handler as W4203, and from 0.30 as E4105 with the new help. Remove the capability type of a label from 0.30 (`c.M(...)` on `c: use L`, Capability for `use L`).
- `emela-driver`: render E4206, W4203 and the new help of E4105, and register the codes.
- `emela-lsp`: the two quick fixes for W4203.
- Tests: rewrite the tests that bind label items or write `use L` into the forms above, and keep one test of each deprecated form for W4203 until 0.30.

## Alternatives

- **Let a capability of L be passed as `use E`**: removes half of the split, by a subtyping rule between capability types. A capability of E is still refused by `use L`, and the label of a bound item still provides nothing by name. The rule exists only for a form whose label does nothing.
- **Keep `use L` as a role in signatures (`fn write(out: use AuditLog)`)**: a function that takes a capability chooses its handler through the argument, so the role is already named by the parameter. Keeping it costs the split and the exception of E4105. A program that needs a capability type that only some handlers have declares a separate effect.
- **Remove `use L` and keep `x = L by H`, typing x as `use E`**: x would be the same capability as with `x = H`, and the label would be written but have no effect. Two forms for one meaning, and E4105 keeps its exception.
- **Remove only the bound label items, and keep `use L`**: from 0.30, no value has the type `use L`, since the expression `use L` is removed too.

- **Name the provider of a label item (`L by c = P`)**: `with AuditLog by log = FileLog { ... }` would open FileLog, bind `log` to its capability (`use Console`), and provide AuditLog by name through the same handler. The name is on the supply on the right of `by`, not on the item, so it agrees with this proposal. It adds a form, and it is left to a separate proposal.

## Prior art

- Capability-passing effect systems, in which a handler is passed as a value and the effect it handles is part of its type, distinguish two handlers of the same effect by the value, not by renaming the effect. Lexically scoped (named) handlers in the effect systems literature take the same approach. Effect renaming (labels, tags) appears in systems where operations are resolved by name, which is where Emela keeps its labels.

## Open questions

## Decision
