---
title: Name the handler that an item with `by` opens
authors: [somnicattus]
status: draft
issue: 889
touches: [effect.with, effect.label, type.rules, grammar.expr, lsp.hover, diag.list]
requires: [label-no-capability]
related: [effect-by-capability, effect-by-label, named-item-not-by-name, capability-identity]
---

# Name the handler that an item with `by` opens

## Summary

- An item with `by` MAY open a handler and bind it to a name on the right of `by`: `with Clock by clock = FixedClock(0) { body }` and `with AuditLog by log = FileLog { body }`.
- The item opens the handler once. Within the body, the name is the capability of that handler (`use Clock + ClockControl`, `use Console`), and the effect or label on the left of `by` is provided by name through the same handler.
- The name is on the handler, not on the item: a named item still takes no item with `by` (`label-no-capability`, #1008). The item provides by name as an item without a name does, and binds the handler as a named item `c = P` does.
- The right of `=` MUST make a handler: a handler (`H`, `H(arguments)`) or an item that opens a handler member (`F.M(arguments)`, `L2.M(arguments)`, `c2.M(arguments)`). A provider by name or a capability there (`E by c = E`, `L by c = E`, `L by c1 = c2`) is E4105: it makes no handler, so it is two things that share nothing (`L by E` with `c = E`; `L by c2` with the statement `c1 = c2` in the body), or provides an effect that is already provided (`E by c = E`).

## Motivation

### One handler, used both through a capability and by name

A program often needs the same handler both ways: passed as a capability to code that takes `use E`, and provided by name to code written with `uses { E }` or `uses { L }`.

```emel
effect Clock {
  fn now() -> Int
}

effect ClockControl {
  fn advance(seconds: Int) -> ()
}

fn run_jobs() -> Int uses { Clock } {
  clock <- Clock
  clock.now()
}

fn skip_a_minute(ctl: use ClockControl) {
  ctl.advance(60)
}
```

A test overrides the Clock of a layer with a fake handler, `handler FixedClock(t: Int): Clock + ClockControl`, and controls it through its capability. Since `named-item-not-by-name` (#863), `with AppLive, clock = FixedClock(0)` provides nothing by name, so `run_jobs` calls the Clock of AppLive. Written without a name, `with AppLive, FixedClock(0) { ctl <- ClockControl; ... }` provides both by name, but an effect alias cannot be passed as an argument (E4404), so `skip_a_minute(ctl)` cannot be written. #863 left this case open: "No form is added for a named item that also provides its effect by name … except when the capability is passed as an argument", and "Adding a form later does not change the meaning of programs written under this proposal".

A label is in the same position:

```emel
effect AuditLog of Console

fn write_audit() uses { AuditLog } {
  out <- AuditLog
  out.print_line("audit")
}

fn rotate(out: use Console) {
  out.print_line("rotate")
}
```

Under `label-no-capability` (#1008), `with log = FileLog` gives `log: use Console` and provides nothing by name, and `with AuditLog by FileLog` provides AuditLog by name and gives no capability.

In both cases, opening the handler twice (`with clock = FixedClock(0), FixedClock(0)`, `with log = FileLog, AuditLog by FileLog`) makes two handlers, with separate state, and runs init and release twice.

With `effect-by-capability` (#1002), the two are joined by nesting:

```emel
with AppLive {
  with clock = FixedClock(0) {
    with Clock by clock {
      skip_a_minute(clock)
      run_jobs()
    }
  }
}
```

This proposal writes it as one item:

```emel
with AppLive, Clock by clock = FixedClock(0) {
  skip_a_minute(clock)
  run_jobs()
}

with AuditLog by log = FileLog {
  rotate(log)
  write_audit()
}
```

#889 reports both directions: from the body of a named item, a function that uses the effect by name cannot be called, and from the body of an item without a name, a capability can be passed to a function that takes `use E` only through `use E` written as an expression, which is deprecated (W4401). This proposal gives both at once, for a handler that the item makes. `effect-by-capability` (#1002) gives one direction for a capability that already exists (`E by c`, `L by c`).

### What one item gives that the nesting does not

- The effect or label is provided in the same with as the other items. It takes part in their precedence (`Clock by clock = FixedClock(0)` overrides the Clock of AppLive in the same with), and it can meet their requirements (`with AuditLog by log = FileLog, AuditReporter`, where AuditReporter requires AuditLog). With the nesting, these items have to be split across withs.
- The handler and what it is provided as are written together, at the place where the handler is made.
- It does not depend on `effect-by-capability` (#1002).

### Why the name goes on the handler

`label-no-capability` (#1008) makes a named item take a supply on the right of `=`, and never an item with `by`: an item with `by` serves only provision by name, and a named item provides nothing by name. In `E by c = P` and `L by c = P`, c names what P opens, which is a handler, and the item as a whole provides E or L by name. The capability is of the handler, so a label still has no capabilities.

#863 considered a mark on the item (`with FixedClock as clock`), used only for this case, and added no form; #732 had rejected `as` for every named item. `by c = P` uses the `c = P` that every named item uses, inside the item that provides by name.

### Why the right of `=` makes a handler

The form joins two things in one item: providing by name, and binding a name to the provider. It says something that two items cannot only when the item opens the handler: both uses then share one handler. When P opens a handler, two items open it twice.

When the provider already exists, nothing is opened, and the form splits into two things with nothing to share:

- `E by c = E` would provide E by the provider of E it already has, and bind c to it (`c = E`).
- `L by c = E` (E an effect or a label) is `L by E` with `c = E`. Both refer to the provider of E in scope.
- `E by c1 = c2` and `L by c1 = c2` are `E by c2` and `L by c2` (`effect-by-capability`, #1002) with the statement `c1 = c2` in the body, which binds another name to the same capability and can already be written.

`c1 = c2` needs no with: a capability is a value, and a statement in the body binds it to another name. `c = E` and `c = L`, which bind a capability of the provider by name in scope, have no such statement: an effect alias cannot be passed as an argument (E4404), and `use E` written as an expression is deprecated (W4401). They are not with items either, and this form does not add them in a restricted shape. They are the remaining direction of #889, and are left to a separate proposal: `x = E` is easily confused with a handler written without parentheses (`x = H`), so it is to follow #904, under which the items that a with opens are written with parentheses.

## Proposal

### Syntax

In `[grammar.expr]`, after `by`, a `lower_name` followed by `=` names the handler that the supply makes:

```ebnf
with_item  = lower_name "=" supply                                    (* a named item; 8.3 *)
           | supply [ "by" by_right ]                                 (* by is in 8.3, 8.9 *)
by_right   = [ lower_name "=" ] supply | lower_name | "self"
```

`self` is a reserved word and cannot be the name. `lower_name | "self"` is `E by c` and `L by c` of `effect-by-capability` (#1002).

### Meaning

In `[effect.with]`, `E by c = P`, where E is an effect that is not a label, and, in `[effect.label]`, `L by c = P`, where L is a label of E:

- P MUST make a handler: a handler (`H`, `H(arguments)`, with type arguments as for an item) or an item that opens a handler member (`F.M(arguments)`, `c2.M(arguments)`, where F is an effect or a label). A built-in handler that has the name of its effect is a handler here, since the right of `=` is on the right of `by` (`[module.resolution]`): `Queue by q = Queue` opens a new queue. An effect, a label or a capability on the right of `=` is E4105.
- The effects that P implements (the effects of H, or effects(M)) MUST include E, or the underlying effect of L (otherwise E4203). For `E by c = P`, when E has type parameters, its type arguments MAY be omitted, and E then takes the type arguments of that effect of P; when written, they MUST match it (E4203; E3101 if the count is wrong). For `L by c = P`, the type arguments are those that L writes for E.
- The item opens P as the item P does: the arguments are treated as for `H(arguments)`, P is initialized with the items of the with, and released when the with ends. P is initialized, and its arguments are evaluated, even when a later item of the same with overrides what the item provides by name, as for a named item, since c is bound to it.
- Within the body, c is bound to the capability of the handler opened, with the type that the named item `c = P` would give it (`use F1 + ... + Fn`). As for a named item, c keeps referring to that handler even when another item of the same with or an inner with provides the same effect, and c is in scope only in the body, not in the other items of the same with.
- `E by c = P` provides E by name through the same handler, together with the labels of E declared `default` (8.9), and no other effect of P. `L by c = P` provides only L, not E nor the labels of E declared `default`.
- For precedence and requirements, the item is an item without a name that provides E or L: it takes part in the precedence among the items without a name, and it can meet the requirements of the other items of the same with. `L by c = P` is a label item without a name: E4204 counts it, and W4201 applies to it.
- An item with `by` is never on the right of the `=` of a named item (`label-no-capability`, #1008), so `x = E by c = P` and `x = L by c = P` are E4105.
- Only a with takes the form; a layer does not. Label items and names in layers are outside this proposal.
- The text that lists what can be written on the right of `E by ...` (E4202), the items that provide the `default` labels of E, the label items of W4201, and the label items that make a handler (`[effect.label]`) include the new form. The capabilities that the hover names (`[lsp.hover]`) include c.

### Typing rules

In `[type.rules]`, an item `E by c = P` or `L by c = P` adds { E } (and the `default` labels of E) or { L } to provides(H) and the requirements of P to requires(H), as the item P does, and binds c in e as the named item `c = P` does.

## Diagnostics

- [ ] **E4105**: extended to `E by c = P` and `L by c = P` where P is an effect, a label or a capability, and to `x = E by c = P`. The message is ``provider `Console` of `AuditLog` cannot be bound to a name: it makes no handler``. The help is ``= help: write `AuditLog by Console` without `log =` `` where P is an effect or a label, except for `E by c = E`, where it is ``= help: `Clock` is already provided by name`` (as E4404 says for `E by alias`); where P is a capability, ``= help: write `AuditLog by out` without `log =`, and use `out` in place of `log` ``.
- [ ] **E4202**: `c = P` can be written on the right of `E by ...`. The message becomes ``only a label, a capability, or a named handler can be plugged into effect `Console` with `by`, found handler `SystemConsole` ``.
- [ ] **E4203**: extended to `E by c = P` and `L by c = P` where the effects that P implements do not include E or the underlying effect of L, or the type arguments written on E differ.
- [ ] **W4201**: applies to `L by c = P` as to `L by P`; W4201 already warns of a label item that is never used. Where c is used in the body, the help is ``= help: write `log = FileLog` without `AuditLog by` ``. No warning is added for `E by c = P` whose E is never used: no item that provides an effect that is not a label has one.

## Compatibility

Purely additive. `E by c = P` and `L by c = P` are syntax errors (E1101) before this proposal. No program that compiles changes meaning. It can land in a patch release, after `label-no-capability` (#1008).

## Implementation

- `emela-syntax`: parse `lower_name "="` after `by` (`crates/emela-syntax/src/parser/grammar/expressions.rs`); `editors/tree-sitter-emela/grammar.js`.
- `emela-resolve`: bind c in the body of the with as for a named item.
- `emela-types`: type c as the capability of the handler; reject a P that makes no handler (E4105) or does not implement E (E4203); provide E (with its `default` labels) or L.
- `emela-core`: open P as the item P, always initialize it, provide E or L by name through it, and bind it to c as for a named item.
- `emela-driver`: the E4105, E4202 and W4201 messages and helps.
- `emela-lsp`: show c as the capability that a type records (`[lsp.hover]`).
- `emela-fmt`: format `E by c = P` with a space on each side of `=`.

## Alternatives

- **Nest withs (`with clock = FixedClock(0) { with Clock by clock { ... } }`)**: possible with `effect-by-capability` (#1002), and needs no new form. It cannot take part in the precedence or meet the requirements of other items of the same with, and it separates the handler from what it is provided as.
- **Allow `x = L by P` again, typing x as `use E`**: `label-no-capability` (#1008) removed it. The name would be on the item, which provides L by name, while x would name the handler of P; and a named item provides nothing by name.
- **Allow any provider on the right of `=` (`L by c = E`, `L by c1 = c2`)**: each makes no handler, and is two things with nothing to share (`L by E` with `c = E`; `L by c2` with the statement `c1 = c2` in the body). It would add `c = E` only inside an item with `by`, while it is not a with item on its own.
- **Restrict the form to labels**: the effect case is the one #863 left open (a capability passed as an argument while its effect is provided by name). Restricting it to labels keeps the nesting as the only way for an effect.
- **Write the name after the item (`with Clock by FixedClock(0) as clock`)**: a second way to bind a name, used only here, beside `x =`. #732 rejected `as` for every named item.

## Prior art

- Named handlers (Xie, Cong, Ikemoto, Leijen, "First-class names for effect handlers", OOPSLA 2022) bind a handler instance to a name in the scope where it is installed, and the same instance also handles the operations resolved dynamically in that scope.

## Open questions

## Decision
