---
title: Parameters and handler members for layers
authors: [somnicattus]
status: implemented
issue: 904
touches: [effect.decl, effect.use, effect.with, effect.layer, grammar.decl, type.rules, dyn.with, lsp.hover, diag.list]
requires: []
related: [unbound-member-item, handler-init-arguments, handler-member]
pr: 999
decided: 2026-12-08
---

# Parameters and handler members for layers

## Summary

- A `layer` is redefined as a declaration that bundles items to be opened together when the layer is opened in a `with` or in another `layer`, rather than a static list of handlers.
- A `layer` MAY declare parameters (`layer AppLive(db_url: String, kv: String) { ... }`), including parameters of capability types (`use E`) and capability-bound types. Arguments are passed when the layer is opened (`with AppLive(db_url: url, kv: "cache") { ... }`) and MAY be referenced in the pure argument expressions of its items.
- An item of a `layer` MAY open a handler member, either by effect name (`Files.Open(path: conf)`) or through a capability parameter of the layer (`fs.Scratch()`), providing the member's effects by name as an unbound handler member item does in `with` (`unbound-member-item`, #895). E4105 no longer applies to handler members in a layer.
- Hover on a `layer` (`[lsp.hover]`) shows its parameters, its handler member items without arguments, and an `init fails E` line when the `init`s of its items can fail.
- Label items (`L`, `L by P`, `L.M(...)`), named items (`x = ...`), type parameters on layers, and mandatory parentheses for zero-parameter layers (`with AppBase()`) are out of scope of this proposal.

## Motivation

### Passing runtime values into a layer requires breaking the bundle apart

`handler-init-arguments` (#389) allowed a handler's `init` to take parameters, and restricted the arguments of a layer item to pure expressions (`[effect.layer]`) because the items of a layer have no defined evaluation order. As a result, any handler whose `init` needs a runtime value (such as a database URL read from the environment, a binding name, a configuration path, or an outer capability) cannot be configured through a layer:

```emel
layer AppLive {
  EnvConfig
  ConsoleLogger
  SystemClock
  WorkerKv(binding: "KV")
}

fn main() {
  kv_name = read_kv_name()
  with AppLive, WorkerKv(binding: kv_name) { run_server() }
}
```

The current specification explicitly tells users to list the handler again after the layer to override it (`[effect.layer]`, E3201, E4301). When several handlers in a bundle take runtime values (a database URL, a cache binding, a config path), either each one has to be overridden at every `with`, or those handlers have to be left out of the layer altogether, defeating the purpose of bundling them. Wrapping the values in a dedicated `Config` effect works around this only by reintroducing the boilerplate that `handler-init-arguments` was meant to avoid.

### A handler member cannot be bundled in a layer

`[effect.with]` currently forbids handler members in a layer (E4105):

```emel
effect ReadFile {
  fn read() -> String
}

effect Files {
  handler Open(path: String): ReadFile
}

handler MemFiles: Files {
  handler Open(path: String): ReadFile {
    init(path: String) { Self(path:) }

    fn read() { self.path }
  }
}

layer App {
  MemFiles
  Files.Open(path: "app.conf") # currently E4105
}
```

`handler-member` (#624) gave the reason "A handler member is not an item of a layer: a layer has no binding." That reason depended on handler member items requiring a name (`x = Files.Open(...)`). After `unbound-member-item` (#895), an item without a name that opens a handler member is valid in `with` and provides `effects(M)` by name. The original reason no longer holds: a resource opened from a handler member (such as an application-wide configuration file or a connection pool opened from a parent effect or capability) cannot be bundled alongside the other handlers of an application solely because it is opened through a handler member rather than a top-level handler.

### Layers as reusable `with` item bundles

Today `[effect.layer]` describes a layer as "a declaration that gives a name to a bundle of handlers." In practice, a `with` opens handlers, handler members, and other layers together, and users want a `layer` to bundle those items under a single name. Redefining `layer` as a declaration whose items are opened when the layer is opened—with parameters for passing runtime values and capabilities into those items and support for `E.M(...)` and `c.M(...)`—establishes the foundation toward letting a `layer` hold the same unbound items as `with`.

## Proposal

### Syntax

`layer_decl` in `[grammar.decl]` MAY declare a parameter list after the layer's name:

```ebnf
layer_decl = "layer" type_name [ "(" [ params ] ")" ] "{" supply { sep supply } "}"
```

The grammar rule `supply` already accepts both `type_ref [ "." type_name ] [ "[" type { "," type } "]" ] [ "(" [ args ] ")" ]` and `lower_name "." type_name "(" [ args ] ")"`, so `AppLive(db_url: url, kv: "cache")` (a layer with arguments in a `with` or in another `layer`), `Files.Open(path: conf)`, and `fs.Scratch()` all parse without changing `supply` or `with_item`.

Each parameter of a `layer` MUST be a `lower_name` with a type annotation (as for `init`, E3006). Duplicate parameter names are a compile error (E2109). Empty parentheses (`layer AppBase() { ... }`) are allowed in the declaration and mean the same as omitting them (`layer AppBase { ... }`), matching `init()` in `[grammar.decl]`.

```emel
layer AppBase {
  EnvConfig
  ConsoleLogger
  SystemClock
}

layer AppLive(db_url: String, kv: String) {
  AppBase
  PostgresUsers(url: db_url)
  WorkerKv(binding: kv)
}

layer AppFiles(conf: String, fs: use Files) {
  MemFiles
  Files.Open(path: conf)
  fs.Scratch()
}

fn main() {
  url = read_db_url()
  with outer = MemFiles {
    with AppLive(db_url: url, kv: "cache"), AppFiles(conf: "app.toml", fs: outer) {
      run_server()
    }
  }
}
```

- A layer that declares no parameters (whether written `layer AppBase` or `layer AppBase()`) is opened without parentheses (`with AppBase`, or `AppBase` inside another layer), matching handlers whose `init` takes no parameters (`[effect.handler]`). Passing arguments to a layer without parameters (including `AppBase()`) is a compile error (E4104).
- A layer that declares parameters MUST be given arguments when written as an item of a `with` or of another `layer` (E4104). Arguments are passed by position or by name as in a function call (`[fn.args]`). A trailing `..` in the arguments is a compile error (E2111).
- Mandatory parentheses for zero-parameter layers and handlers (`with AppBase()`, `with ConsoleLogger()`) are left to #904 so that this proposal does not break existing programs.

### Meaning

#### Redefining `layer`

A `layer` is a declaration that bundles items to be opened together when the layer is opened in a `with` or in another `layer`. Its items are handlers, handler members (`E.M(...)`, `E.M` when `M` takes no parameters, or `c.M(...)`), or other layers.

#### Parameters and argument evaluation

- A `layer` MAY take parameters of concrete types, including capability types (`use E`) and capability-bound types. Type parameters on a layer are not supported by this proposal.
- Inside a `layer`, the argument expressions of its items (for handlers, handler members, and nested layers) are limited to pure expressions (E and R are empty), as before, except that they MAY refer to the parameters of that `layer`—including pure expressions that compute from or combine those parameters (such as `PostgresUsers(url: "#{host}:#{port}")` or `Pool(size: workers * 2)`). Referring to a parameter is pure (E and R are empty).
- When a `with` lists a layer with arguments (`with AppLive(db_url: read_url(), kv: read_kv()) { ... }`):
  - The arguments of the layer are evaluated outside the `with`, in the order the items of the `with` are written, before any `init` runs (`[dyn.with]`). Each argument is evaluated once, even if several items of the layer refer to the same parameter.
  - The E and R of the layer's arguments are added to the E and R of the `with`, as for `H(arguments)` (`[effect.with]`).
  - Overriding: a layer is expanded into its items (handlers and handler members) before precedence is applied (`[effect.with]`). A later item in the same `with` overrides individual items expanded from the layer for the same effect, as before (`with AppLive(db_url: url, kv: "cache"), FixedClock { ... }`).
  - If **every** item expanded from a layer is overridden by later items of the same `with`, the layer's arguments are not evaluated, and their E and R are not included in the E and R of the `with` (they are still resolved and type-checked). If at least one item expanded from the layer is not overridden, all of the layer's arguments are evaluated, and their E and R are included in the E and R of the `with` (even if the specific item that referred to a parameter was overridden).
  - For each non-overridden item expanded from a layer, its pure argument expressions are evaluated with the values of the layer's parameters in step 1 of `[dyn.with]`, before any `init` runs (so a defect in a pure argument expression happens before any `init`, and no `release` runs). For an overridden item, its argument expressions are not evaluated.
- When a `layer` includes another `layer` with arguments (`layer Outer(x: String) { Inner(y: x) }`), the arguments passed to `Inner` are pure expressions that MAY refer to `Outer`'s parameters. When `Outer` is expanded, `Inner`'s parameters are bound to those values.
- A `layer` still cannot be bound to a name in `with` (`with x = AppLive(...)` is E4105).

#### Handler member items in a `layer`

- An item of a `layer` MAY open a handler member:
  - By effect name: `E.M(arguments)` (or `E.M` when `M` takes no parameters), where `E` is an effect (with its type arguments, if any) and `M` is one of its handler members.
  - Through a capability parameter of the layer: `c.M(arguments)` (including `c.M()` when `M` takes no parameters, matching `supply` in `[grammar.decl]`), where `c` is a parameter of the layer whose type is a capability of an effect that has handler member `M`.
- As in `with` (`[effect.with]`, `unbound-member-item`), the item provides `effects(M)` by name and requires `{ E }` (for `E.M(...)`) or `{ c }` (for `c.M(...)`).
- Because a layer is expanded into its items in `with`:
  - `E.M(...)` opens `M` of the innermost handler that provides `E` by name at the `with`—including an item without a name in the same `with` (whether from the same layer, another layer, or a later item that overrides the layer's provider of `E`). In `layer AppFiles(conf: String, fs: use Files) { MemFiles, Files.Open(path: conf), fs.Scratch() }`, `Files.Open` opens `Open` of `MemFiles`; in `with AppFiles(conf: "a", fs: outer), OtherFiles { ... }`, `OtherFiles` overrides `MemFiles`, and `Files.Open` opens `Open` of `OtherFiles`.
  - `c.M(...)` opens `M` of the handler that provides the capability passed for `c` (from outside the `with`). In the example above, `fs.Scratch()` opens `Scratch` of `outer`, regardless of `MemFiles` or `OtherFiles` in the same `with`.
  - If `E` is not provided by another item in the same `with`, `E` remains in the requirements of the layer and in the R of the `with`, satisfied by an enclosing `with` or the caller.
- Initialization and release order (`[effect.layer]`, `[dyn.with]`): a handler member item is ordered with the other items of the layer and the `with` by its requirement (`{ E }` or `{ c }`). Release runs in reverse order.
- Duplicate effects (E4102): a handler member item counts as providing every effect in `effects(M)`. Two items in the same layer providing the same effect—whether handlers, handler members, or both—are E4102. Listing the same handler member twice in the same layer is also E4102.
- Requirement cycles (E4101): a cycle involving a handler member item's requirement `E` and `effects(M)` is reported at the layer member, as for handlers.
- Suspension (`[effect.decl]`): opening a `suspend handler` member as an item of a layer counts as a call that may suspend (for both opening and release when the layer is opened in a `with`, E4303).
- Built-in effects with the same name as their handler (`Semaphore`, `[module.resolution]`): `Semaphore.Permits(n: 1)` in a layer refers to the effect `Semaphore` before `.`, as already specified for `E.M(...)` in `with`.

#### What remains out of scope for `layer` items

- Named items (`x = H`), label items (`L`, `L by P`), and label handler members (`L.M(...)`) are not allowed in a `layer`, as before.
- Type parameters on `layer` (`layer App[A](...)`) are deferred to a future proposal.

### Typing rules

- A `layer` declaration is checked once at its declaration:
  - Its parameter types are checked as concrete types. As for a function (`[type.rules]`), a parameter of type `use E` or a capability-bound type gives the layer a capability set parameter decided at each `with` or nested `layer` where the layer is opened.
  - The argument expressions of each item (handler, handler member, or nested layer) are checked against the parameters of that handler's `init`, handler member, or nested layer, in an environment containing only top-level definitions and the layer's parameters. Their E and R MUST be empty (E3201, E4301).
  - For a handler with type parameters listed in a layer (`[effect.layer]`), its type arguments are inferred from the arguments of its `init`—which now includes references to the layer's parameters (whose types are concrete). If they are not determined, they MUST be written (E4107).
  - `provides(L)` is the union of `provides(H)` for handler items, `effects(M)` for handler member items, and `provides(L')` for nested layers. `requires(L)` is the union of `requires(H)`, `{ E }` (for `E.M(...)`), `{ c }` (for `c.M(...)`), and `requires(L')` (with nested layer capability parameters substituted by the arguments passed to `L'`), minus `provides(L)` (except that an item's requirement on its own provided effect is satisfied from outside, `[effect.with]`).
  - The E of the layer's initialization is the union of the Es of the `init`s of its non-overridden handler and handler member items.
- At `with L(a) { e }`:
  - `a` is checked against the parameters of `L` with the same rules and diagnostics as a call of a function (`[fn.args]`, E3101, E3103, E3104, E3001, E4403). Each capability set parameter of `L` is instantiated with the capability set of the corresponding argument in `a`.
  - In `[type.rules]`, the row for `with H { e }` covers a layer `L(a)`: if at least one item expanded from `L` is not overridden, `Ea` is added to the E of the `with` and `Ra` is added to the R of the `with`, alongside the E of `init` and `provides`/`requires` of the non-overridden expanded items (with capability parameters substituted by the arguments' capability sets).

### Tooling (`[lsp.hover]`)

- Hover on the name of a `layer` displays its parameter list when it has parameters: `layer AppLive(db_url: String, kv: String) { EnvConfig, ConsoleLogger, SystemClock, PostgresUsers, WorkerKv }` (in initialization order; without parentheses when the layer has no parameters).
- A handler member item in the layer's hover is displayed as written without its arguments (`Files.Open`, `fs.Scratch`), matching `[lsp.hover]` for handler member items in `capabilities: ...`.
- If the union of the Es of the `init`s of the layer's items is not empty, an `init fails E` line is added, matching handlers in `[lsp.hover]`.
- If the layer has requirements not satisfied inside it, a `uses { R }` line is added (listing capability parameters by name, as for functions and closures in `[lsp.hover]`).

## Diagnostics

- [x] **E2111**: extended to cover a trailing `..` in the arguments of a layer item (`with AppLive(db_url: u, ..x)`), with the message ``layer `AppLive` cannot be updated``.
- [x] **E3006**: extended to cover a parameter of a `layer` without a type annotation, with the message ``parameter `db_url` of layer `AppLive` needs a type``.
- [x] **E3201 / E4301**: the help for an impure argument inside a layer item is updated to suggest taking the value as a parameter of the layer (as well as listing the handler after the layer): ``= help: the arguments in a layer must be pure; take the value as a parameter of `AppLive`, or list `WorkerKv` after the layer: `with AppLive, WorkerKv(...) { ... }` ``.
- [x] **E4102**: covers handler member items (`E.M(...)`, `c.M(...)`) in a layer alongside handlers, showing the member without its arguments (`Files.Open`, `fs.Scratch`) in the message.
- [x] **E4104**: extended to cover a `layer` with parameters written without arguments (``layer `AppLive` needs arguments``, help: ``= help: write `AppLive(db_url: ..., kv: ...)` ``), and a handler member with parameters written without arguments as an item of a `layer` (`E.M`), while keeping ``layer `AppBase` takes no arguments`` for a layer without parameters written with arguments (including `AppBase()`).
- [x] **E4105**: the case of a handler member written as an item of a layer is removed, with its message ``handler member `Open` cannot be an item of layer `App` ``. The other cases (a layer bound to a name, a label item that makes no handler bound to a name) are unchanged.
- [x] **E4106**: description updated from "outside an item of with and an init" to "outside an item of a with or a layer and an init".
- [x] **E3101, E3103, E3104, E3001, E2109, E4403**: apply to layer parameters and layer arguments in the same way as to function and `init` parameters and arguments.

No new diagnostic code is added.

## Compatibility

This proposal is purely additive:

- Every existing `layer` declares no parameters and is opened without parentheses, which continues to compile with the same meaning.
- Handler member items in a `layer` were previously E4105, so accepting `E.M(...)` and `c.M(...)` does not break any compiling program.
- Because the change is backwards-compatible, it can land in a patch release (`docs/release.md`), independently of the parentheses change in #904.

## Implementation

- `emela-syntax`: parse an optional parameter list `(` `[ params ]` `)` on `layer_decl` in `crates/emela-syntax/src/parser/grammar/items.rs` and record it on `LayerDecl` in `crates/emela-syntax/src/ast/items.rs`.
- `emela-fmt`: format the parameter list of `layer_decl` using the same header rules as `fn` (`[fmt.decl]`).
- `emela-resolve`: resolve layer parameter types and bind parameter names in the scope of the layer's item argument expressions and `c.M(...)` receivers; allow `E.M(...)` and `c.M(...)` in layer items and continue rejecting `L.M(...)`.
- `emela-types`:
  - Record layer parameter signatures (including capability set parameters) in `Signatures`, check E3006 / E2109, and check arguments of `L(args)` in `with` and nested `layer`s (E4104, E3101, E3103, E3104, E3001, E4403).
  - In `crates/emela-types/src/decl/layer.rs`, allow `Supplier::Member` (both `MemberProvider::Effect` and `MemberProvider::Cap`, `named: true`) in layers, include `effects(M)` in E4102 and `{ E }` / `{ c }` in E4101/ordering, substitute capability set parameters when expanding layers, and track per-layer argument sources through nested layer expansion so that `with` evaluates a layer's arguments once when at least one expanded item survives overriding and skips them when all expanded items are overridden.
- `emela-core`: lower layer arguments to bindings evaluated once in step 1 of `[dyn.with]` before any `init` runs; evaluate pure item argument expressions that refer to layer parameters using those bindings (rather than lowering them to top-level `const`s in `crates/emela-core/src/lower/with.rs`), pass capability parameter bindings to `c.M(...)` receivers, and lower expanded handler member items as unbound handler member items (`#895` / `#968`).
- `emela-lsp`: include layer parameters, `E.M` / `c.M` member names, and `init fails E` in layer hover (`[lsp.hover]`).
- `emela-driver`: update diagnostic rendering for E2111, E3006, E3201, E4301, E4102, E4104, and remove the layer-member case of E4105.
- `tree-sitter`: update `layer_decl` in `editors/tree-sitter-emela/grammar.js` to accept an optional parameter list.

## Alternatives

- **Keep layers parameterless and rely on overriding (`with AppLive, WorkerKv(binding: name)`)**: leaves runtime-configured handlers outside the layer, forces callers to repeat overrides at every `with`, and cannot pass a shared value to multiple handlers in the same layer without a dedicated `Config` effect.
- **Evaluate layer arguments unconditionally even when all items are overridden**: simpler in `with` checking, but inconsistent with `with H(arg), H2` where an overridden handler's arguments are not evaluated and do not contribute to E or R. Skipping evaluation only when *all* expanded items are overridden keeps the rule consistent without leaking which individual item uses which parameter.
- **Require parentheses for zero-parameter layers (`with AppBase()`) in this proposal**: consistent with the long-term direction in #904, but breaking for all existing layers and inconsistent with zero-parameter handlers (`with ConsoleLogger`) until #904 is decided for 0.30.
- **Disallow capability types (`use E`) and `c.M(...)` in layers**: would prevent bundling a handler whose `init` takes a capability (`Audit(db:)`) or a handler member opened from a capability (`fs.Scratch()`), even though both are already valid in `with`. Allowing them uses the same capability set parameterization as functions and requires no new diagnostic code.
- **Allow label items (`L`, `L by P`, `L.M(...)`) in layers now**: requires specifying how `default` labels, E4204, and W4201 interact with layer expansion and overriding. Deferred to a separate proposal once parameterized layers are in place.
- **Allow type parameters on layers (`layer App[A](...)`)**: adds polymorphism and type-argument inference/syntax (`App[Int](...)`) to layers before the simpler monomorphic case is settled. Deferred to a future proposal.

## Prior art

- **Parameterized handler bundles / effect modules**: grouping multiple effect handlers parameterized by configuration values into a single reusable unit appears in effect systems with modular handlers and dependency-injection layers (such as ZIO's `ZLayer` and Scala/Koka module-style handler constructors). Emela's `layer` remains a compile-time-expanded bundle whose items participate in per-effect overriding and dependency-based initialization order inside `with`, rather than a first-class runtime value.

## Open questions

## Decision

The arguments of the items of a layer had to be pure, so a handler whose init needs a value known only at run time could not be bundled: it was left out of the layer or listed again after it at every with. A handler member could not be an item of a layer at all (E4105), for a reason that `unbound-member-item` removed: an item without a name now opens a handler member in a with. A layer now takes parameters, including capabilities, which the arguments of its items may refer to, and its items may open handler members through an effect (`E.M(...)`) or a capability parameter (`c.M(...)`). The arguments of a layer are evaluated once, before any init, and are not evaluated when every item expanded from the layer is overridden, as the arguments of an overridden handler are not; evaluating them always would make a layer differ from the handlers it expands to. The change is additive: a layer without parameters is opened as before, and parentheses for layers and handlers without parameters are left to #904. Label items, named items and type parameters in layers are left to later proposals, since each needs its own rules for expansion and overriding.
