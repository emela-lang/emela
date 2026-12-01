---
title: Provide an effect or label from a capability with E by c and L by c
authors: [somnicattus]
status: draft
issue: 889
touches:
  [
    glossary.terms,
    module.resolution,
    effect.with,
    effect.label,
    type.rules,
    grammar.decl,
    grammar.expr,
    diag.list,
  ]
requires: [label-no-capability]
related: [effect-by-label, named-item-not-by-name, unbound-member-item, effect-alias, capability-identity]
---

# Provide an effect or label from a capability with E by c and L by c

## Summary

- Extends the `Provided by Provider` form in `with` (`effect-by-label`, #1001) so that the `Provider` on the right of `by` MAY be an already-initialized capability (`E by c` and `L by c`, including `self` inside a handler).
- `with E by c { body }` provides the effect `E` by name within `body` using the handler of capability `c`, removing `E` from the `R` of `body` and adding the capability set of `c` to the `R` of the `with`.
- `with L by c { body }` provides the label `L` by name within `body` using the handler of capability `c`, removing `L` from the `R` of `body` and adding the capability set of `c` to the `R` of the `with`.
- Neither form runs `init` or `release`, and neither can be bound to a name: a named item takes no item with `by` (`label-no-capability`, #1008), so `with x = E by c` and `with x = L by c` are E4105. This preserves the lifetime and escape guarantees of capabilities.
- This proposal builds on `label-no-capability` (#1008), which builds on `effect-by-label` (#1001). A label has no capabilities there, so the capability `c` is always of effects, never of labels.

## Motivation

### Functions that use an effect by name cannot be called with a capability

After `named-item-not-by-name` (#863), a named item (`with clock = FixedClock`) makes a capability and provides nothing by name, while an item without a name (`with FixedClock`) provides its effect by name and binds no capability. As reported in #889, code that holds a capability value—either from a named `with` item or as a capability parameter (`use E`)—cannot call a function that uses `E` by name (`uses { E }`) with that same handler:

```emel
effect Logger {
  fn info(msg: String) -> ()
}

handler Quiet: Logger {
  fn info(msg) { _ = dbg(msg) }
}

fn by_cap(log: use Logger) {
  log.info("cap")
}

fn by_name() uses { Logger } {
  log <- Logger
  log.info("name")
}

fn main() {
  with q = Quiet {
    by_cap(q)
    by_name() # E4301: q does not provide Logger by name
  }
}
```

The same gap occurs when a function receives a capability as a parameter and wants to call a helper that uses the effect by name:

```emel
fn run_with_clock(clock: use Clock) {
  schedule(clock)
  run_jobs() # uses { Clock }: cannot direct Clock to clock
}
```

And when a handler is opened as a named item so it can be passed as a capability while also serving functions that use it by name:

```emel
with clock = FixedClock {
  with Clock by clock {
    schedule(clock) # passed as a capability
    run_jobs()      # uses Clock by name; served by clock
  }
}
```

Today there is no non-deprecated way to bridge a capability back to provision by name:
- Opening the handler a second time without a name (`with FixedClock`) creates a separate handler instance with separate state and runs `init` and `release` twice.
- Writing a forwarding handler `handler Wrap(inner: use Clock): Clock` requires boilerplate for every operation of `Clock` and still does not work for built-in effects such as `TaskGroup` or `Semaphore` (where writing a user handler is E4003).

### Plugging an existing capability into a label

Labels (`[effect.label]`) currently accept a handler (`L by H`), an effect (`L by E`), another label (`L1 by L2`), or a handler member (`L by F.M(...)`, `L by c.M(...)`) on the right of `by`, but not an already-initialized capability `c`:

```emel
effect AuditLog of Console

fn report(audit: use Console) {
  with AuditLog by audit {
    write_audit() # uses { AuditLog }; served by audit
  }
}
```

Allowing a capability on the right of `by` covers both `E by c` and `L by c` under the same `Provided by Provider` rule introduced by `effect-by-label` (#1001).

### Preserving lifetime checking without widening capabilities

Capabilities in Emela are tracked in `R` by identity (`[effect.escape]`), and a capability is never widened to its effect (`[effect.use]`). Directing `E` (or `L`) to `c` inside a `with` expression (`with E by c { body }`) scopes the provision by name to the `with` block:
- The `R` of `with E by c { body }` contains `c`, so `c` cannot outlive the outer `with` that created it (E4405).
- Within `body`, `with E by c` provides `E` by name, so any capability-bound value of `E` created inside `body` cannot escape `with E by c` (E4405), and therefore cannot outlive `c` either.

This addresses one of the two directions in #889 (capability -> by-name provision). The other direction (by-name provision -> capability) is left to a separate proposal.

## Proposal

### Syntax

Extend `by_right` in `[grammar.expr]` to accept a capability name (`lower_name`) or `self`, and allow `type_arg` (including set type arguments such as `TaskGroup[E, { Http, Async, R }]`) in `supply` in `[grammar.decl]`:

```ebnf
supply     = type_ref [ "." type_name ] [ "[" type_arg { "," type_arg } "]" ] [ "(" [ args ] ")" ]
           | lower_name "." type_name "(" [ args ] ")"
with_item  = lower_name "=" supply
           | supply [ "by" by_right ]
by_right   = supply | lower_name | "self"
```

Because `supply` starts with `type_ref` or `lower_name "." type_name "("`, a `lower_name` not followed by `.` (and `self`, which is a reserved word) is unambiguous.

```emel
with clock = FixedClock {
  with Clock by clock {
    schedule(clock)
    run_jobs()
  }
}
```

With a parameterized effect (type arguments MAY be written or omitted and inferred from `c`):

```emel
fn bump(st: use State[Int]) {
  with State by st {
    inc()
  }
}

fn bump_explicit(st: use State[Int]) {
  with State[Int] by st {
    inc()
  }
}
```

With a built-in effect with set type parameters:

```emel
fn run_tree() {
  with g = Task.Group {
    with TaskGroup by g {
      spawn_tree(3)
    }
  }
}
```

With a label:

```emel
effect AuditLog of Console

fn report(out: use Console) {
  with AuditLog by out {
    write_audit()
  }
}
```

With a multi-effect capability (`use Query + Execute`):

```emel
fn read_only(tx: use Query + Execute) {
  with Query by tx {
    fetch_users() # uses { Query }
  }
}
```

With `self` inside a handler operation body:

```emel
handler PrefixedLogger(prefix: String): Logger {
  init(prefix: String) { Self(prefix:) }

  fn info(msg) {
    with Logger by self {
      log_with_context(msg) # uses { Logger }; served by self
    }
  }
}
```

### Meaning

In `[effect.with]` and `[effect.label]`, the `Provider` on the right of `by` MAY be a `lower_name` or `self` (`c`) referring to a capability value:

- **Matching rule for `E by c` and `L by c`**:
  - Let `U` be the effect on the left if it is not a label (`E`), or the underlying effect of the label on the left if it is a label (`L` of `U`).
  - The capability type of `c` (`use F1 + ... + Fn`, with its head effects `F1, ..., Fn` determined at the position of the item; otherwise E3005) MUST have some `Fi` that is `U`.
  - This covers `E by c` and `L by c` with `c: use E` (or `use E + ...`). A label has no capabilities (`label-no-capability`), so no `Fi` is a label. A capability type of a label written before 0.30 (deprecated, W4203) has no `Fi` that is `U`, and is E4203.
  - Within the body, the handler of `c` (for that `Fi`) serves the effect or label on the left by name.
- **`provides` and `requires`**:
  - `E by c`: `provides` is `{ E }` (and any `default` labels of `E` not explicitly provided by `by` in the same `with`); `requires` is the capability set of `c`.
  - `L by c`: `provides` is `{ L }`; `requires` is the capability set of `c`.
- **Which effects can appear as `E` in `E by c`**:
  - `E` MAY be any effect that can have a capability value: a user effect or a built-in effect whose capability can exist (such as `TaskGroup`, `Spawn`, `Deferred`, `Semaphore`, or `Queue`). Host effects (`Async`, `ProcessHost`, `PageHost`) and `External` cannot have capability values (`[effect.host]`, `[effect.external]`), so writing one on the left of `by` is rejected (E4202).
  - When `E` has type parameters, its type arguments MAY be written (`State[Int] by st`, `TaskGroup[E, { Http, Async, R }] by g`) or omitted (`State by st`, `TaskGroup by g`).
    - When omitted, `E` takes the type arguments of `Fi` in `c` (which can hold at most one instantiation of `E`, because a handler cannot implement the same effect twice, E4012). If those type arguments are still inference variables (such as `d: use Deferred[?A]` from `with d = Deferred`), they may be determined from the `R` of the body or the requirements of other items in the same `with`. As for other items without a name (`[effect.with]`), if an `E by c` item whose type arguments are not yet determined unifies with an effect provided by another item without a name of the same `with`, it is E4107 and the type arguments MUST be written.
    - When written, the type arguments MUST match `Fi` in `c` (E4203 if they differ; E3101 if the number of type arguments is wrong). For `TaskGroup[E1, R1]` and `Spawn[E1, R1]`, containment (`E1 ⊆ E2` and `R1 ⊆ R2` where `Fi` is `TaskGroup[E2, R2]` or `Spawn[E2, R2]`, matching `[task.group]` and `[task.background]`) is accepted, and the item provides `TaskGroup[E1, R1]` / `Spawn[E1, R1]`.
    - (By contrast, `E by L` and `L by E` in `[effect.label]` keep requiring type arguments on `E` as before, E4008.)
- **No handler is opened**:
  - `E by c` and `L by c` do not run `init` or `release`. They provide the existing handler of `c` under the name `E` or `L`.
  - Binding either form to a name (`with x = E by c`, `with x = L by c`) is a compile error (E4105), by the rule of `label-no-capability`: a named item takes a supply on the right of `=`, and never an item with `by`.
- **Scope of `c`**:
  - `c` is resolved outside the `with`, as for `c.M(...)` and arguments of `H(...)`. It cannot refer to a name bound by another item of the same `with` (`with clock = FixedClock, Clock by clock` does not put `clock` in scope for the second item; write nested `with`s instead).
- **Effect aliases and non-capability values**:
  - If `c` is an effect alias (`c <- E`), it is a compile error (E4404), matching `c.M(...)`.
  - If `c` is not a capability value (e.g. an `Int` or a function), it is a compile error (E4202).
  - If `c` is a capability value whose effects do not match `U`, it is a compile error (E4203).
- **Precedence, overriding, requirements in the same `with`, and warnings**:
  - `E by c` and `L by c` are items without a name, so they participate in precedence (`[effect.with]`) and can satisfy requirements on `E` or `L` of other items in the same `with`.
  - If a later item without a name overrides `E by c`, `E by c` is not used and the capability set of `c` is not added to the `R` of the `with`.
  - `E4204` applies to `L by c` when `L` is given a provider twice among the items without a name of the same `with`.
  - `W4201` applies to `L by c` as a label item (`[effect.label]`). Unused warnings for non-label items (`H`, `E by c`) are out of scope of this proposal.

### Typing rules

In `[type.rules]`, in the row for `with H { e }` (and its prose note on `by` items):

- An item `E by c` without a name adds `{ E }` (and `default` labels of `E`) to `provides(H)` and the capability set of `c` to `requires(H)`.
- An item `L by c` without a name adds `{ L }` to `provides(H)` and the capability set of `c` to `requires(H)`.
- Neither item adds anything to the `E` of `init`.

## Diagnostics

- [ ] **E3005**: applies when the head of the type of `c` on the right of `by` is not yet determined at the position of the item (matching `x.name` and `x.f(...)` in `[type.rules]`).
- [ ] **E4105**: `x = E by c` and `x = L by c` fall under the rule of `label-no-capability` (a named item takes no item with `by`), with their own helps. For `x = E by c`, the help is ``= help: write `Clock by clock` without `x =`; `clock` is already a capability``; for `x = L by c`, ``= help: write `AuditLog by out` without `x =`, and write `audit <- AuditLog` in the body if needed``.
- [ ] **E4107**: applies when an `E by c` item whose type arguments are not yet determined unifies with an effect provided by another item without a name of the same `with` (`[effect.with]`).
- [ ] **E4202**: updated so that the right side of `E by ...` accepts a capability as well as a label (`effect-by-label`), rejecting handlers, handler members, non-label effects, and non-capability values, and the right side of `L by ...` rejects non-capability values.
- [ ] **E4203**: extended to cover `E by c` and `L by c` when `c` is a capability whose effects do not match the effect or underlying effect on the left, e.g. ``capability `log` has type `use Logger`, which does not provide `Clock` ``.
- [ ] **E4301**: the help when an enclosing `with` has a named item of the missing effect is updated to ``= help: remove `tasks =` to provide it by name, add `with TaskGroup by tasks`, or call through `tasks` ``.
- [ ] **E4404**: extended to cover an effect alias written on the right of `by`:
  - for `L by alias` (where `alias <- E` or `alias <- L2`), ``= help: plug in the effect directly: `AuditLog by Logger` `` (or `AuditLog by DebugLog`);
  - for `E by alias` where `alias <- L` (a label of `E`), ``= help: plug in the label directly: `Console by AuditLog` ``;
  - for `E by alias` where `alias <- E` (the same non-label effect), ``= help: `Logger` is already provided by name``.
- [ ] **W4201**: applies to `L by c` as for other label items (`L by P`).

No new diagnostic code is added.

## Compatibility

This proposal is purely additive:
- `lower_name` (without `.Member(...)`) or `self` on the right of `by` was previously a syntax error (E1101).
- No existing compiling program stops compiling or changes meaning.
- Because the change is backwards-compatible, it can land in a patch release, after `effect-by-label` (#1001) and `label-no-capability` (#1008).

## Implementation

- `emela-syntax`: in `crates/emela-syntax/src/parser/grammar/expressions.rs`, allow `LOWER_NAME` (not followed by `.`) or `SELF_KW` after `by` in `with_expr`.
- `emela-resolve`: in `crates/emela-resolve/src/resolve/lower/exprs.rs`, resolve `lower_name` or `self` on the right of `by` in the value namespace (recording `note_use_bound` and checking for effect aliases as for `c.M(...)`, reporting E4404 if it is an effect alias).
- `emela-types`:
  - Add a `Supplier::Cap` variant (holding the resolved capability `ExprId` and the selected effect index/tag) to `crates/emela-types/src/decl/layer.rs`.
  - Check that the head of `c`'s type is determined (E3005) and is a capability type matching the left-hand effect or label (E4202 / E4203, with set containment for explicit type arguments of `TaskGroup` / `Spawn`), allow omitted type arguments on `E` in `E by c` (reporting E4107 if an undetermined `E by c` unifies with another unnamed item of the same `with`), reject arguments on `E` (E4104), reject `x = E by c` / `x = L by c` (E4105), and add `c`'s capability set to `requires` in `with_effects`.
- `emela-core`: in `crates/emela-core/src/lower/with.rs`, lower `Supplier::Cap` by evaluating `c` (projecting the handler for `Fi` if `c` is a multi-effect capability tuple) and binding it with `WithBind::new` (no `init`, no `release`) into the evidence table.
- `emela-driver`: render the updated messages and helps for E3005, E4105, E4107, E4202, E4203, E4301, and E4404.
- `tree-sitter`: update `by_right` in `editors/tree-sitter-emela/grammar.js`.

## Alternatives

- **Allow a named item to also provide its effect by name (e.g. `with FixedClock as clock`)**: rejected in `named-item-not-by-name` (#863) because it only works at the `with` that creates the handler, not for a capability received as a function parameter (`fn f(clock: use Clock)`). `with Clock by clock` handles both cases uniformly.
- **Allow `with clock = FixedClock, Clock by clock` in a single `with`**: would require bindings introduced by earlier items of a `with` to be in scope for later items of the same `with`, which contradicts the rule that all item expressions of a `with` are evaluated outside the `with` and names are bound only within the body (`[effect.with]`, `[dyn.with]`). Nested `with`s keep scoping consistent with `with fs = MemFiles { with fs.Open(p) { ... } }`.
- **Allow an arbitrary expression on the right of `by` (`with Clock by self.clock`, `with Clock by get_clock()`)**: would require specifying evaluation order, `E`/`R` propagation, and override behavior for expressions on the right of `by`, and risks grammar ambiguity with `{` and `,`. Restricting `by_right` to `lower_name | "self"` matches `c.M(...)` (`[grammar.decl]`); binding the expression first (`c = self.clock; with Clock by c { ... }`) already works.
- **Keep `E by c` only and omit `L by c`**: `L by c` is the direct counterpart of `L by E` and `L1 by L2` for capabilities, and uses the exact same mechanism. Omitting it would force a user with `con: use Console` to write two nested `with`s (`with Console by con { with AuditLog by Console { ... } }`).

## Prior art

- **Named handlers and dynamic-to-lexical handler rebinding**: effect systems that support both lexical/capability-passing handlers and dynamic/by-name lookup (such as Koka's named handlers and Scala's context functions / capability passing) provide ways to pass an existing handler instance into a scope that looks it up implicitly. In Emela, `with E by c { ... }` makes the scope explicit and ties the lifetime of the by-name provision to the `with` block via capability sets in `R`.

## Open questions

## Decision
