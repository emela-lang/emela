---
title: Function-level delegation with by in impl and handler
authors: [somnicattus]
status: accepted
issue:
touches: [kw.contextual, trait.impl, effect.handler, type.rules, grammar.decl, fmt.decl, diag.list]
requires: []
related: []
pr: 1029
decided: 2026-12-12
---

# Function-level delegation with by in impl and handler

## Summary

- An fn of an `impl` and an operation of a `handler` (including the operations of an inner handler) can be written `by e` instead of a parameter list and a body `{ ... }`. `fn name by e` is the fn whose body is one call with `e` as the callee; the parameters come from the declaration (the function of the `trait`, the operation of the `effect`).
- The call takes one of three forms, decided by `e`. When `recv.f` finds a function by the method lookup ((2) and (3) of `[type.rules]`), it is the method call `recv.f(...)` (a method reference, which does not pass `self` as an argument). When `x.op` is an operation of a capability value, it is the operation call (`[effect.use]`). Otherwise it is a call of the function value of `e`. The method reference allows, on the right of `by` only, a `recv.f` that is E3106 in any other expression.
- Delegating a whole `type`, `enum`, `error`, `impl` or `handler` is out of scope. Delegation starts at the level of a single function, whose meaning is local and explicit.

## Motivation

Emela has no inheritance. Composition is done by wrapping a type (`[trait.impl]`) and by holding a capability (`[effect.handler]`). The specification lets the methods of an `impl` and the operations of a `handler` omit their parameter and return types, but the parameter list itself and the forwarding call have to be written out every time.

A `handler` that wraps an `effect` with several operations and replaces only some of them (logging, caching, metrics), or that forwards to an existing function or external function as it is, repeats its parameters:

```emel
handler LoggingRepo(inner: use Repo): Repo {
  init(inner: use Repo) { Self(inner: inner) }

  fn query(sql, params, timeout, limit) {
    self.inner.query(sql, params, timeout, limit)
  }

  fn execute(sql, params, timeout) {
    self.inner.execute(sql, params, timeout)
  }

  fn get(id) {
    log <- Logger
    log.info("get #{id}")
    self.inner.get(id)
  }
}
```

This has three problems.

1. **Repeated parameter lists**: even an operation that only forwards has its parameter names written in three places: the declaration, the implementation and the call.
2. **Fragility under change**: when a parameter is added to an operation of an `effect` or a `trait`, or the parameters are reordered, every forwarding implementation has to be rewritten.
3. **Existing functions are hard to reuse**: top-level functions, external functions and operations of capabilities (`self.inner.query`, `[effect.use]`) can all be taken as function values, and a method of a wrapped value (`self.inner.query`) can be written as a call, but the body of an implementation in an `impl` or a `handler` has to receive the parameters and call again.

## Proposal

### Syntax

`[grammar.decl]` gets the form `by expr` in `impl_item` and `handler_item`.

```ebnf
impl_item    = "fn" lower_name "(" [ impl_param { "," impl_param } ] ")" block
             | "fn" lower_name "by" expr

handler_item = "init" [ "(" [ params ] ")" ] [ block ]
             | "release" block
             | [ "suspend" ] "fn" lower_name "(" [ pat_param { "," pat_param } ] ")" block
             | [ "suspend" ] "fn" lower_name "by" expr
             | handler_decl
```

In `[kw.contextual]`, `by` also becomes a keyword after the name of an fn in an `impl` or a `handler`.

Examples:

```emel
@external(js, "console.log")
fn console_log(msg: String) -> ()

@external(js, "./clock_ffi.mjs", "sleep")
suspend fn sleep_milliseconds(ms: Int) -> ()

@external(js, "Date.now")
fn now_milliseconds() -> Int64

# a handler delegating to an external function (a function value)
handler ConsoleLogger: Logger {
  fn info by console_log
}

handler SystemClock: Clock {
  suspend fn sleep by sleep_milliseconds
  fn now() { Instant.from_unix_milliseconds(now_milliseconds()) }
}

# a handler delegating to operations of a capability (an operation)
handler LoggingRepo(inner: use Repo): Repo {
  init(inner: use Repo) { Self(inner: inner) }

  fn query by self.inner.query
  fn execute by self.inner.execute

  fn get(id) {
    log <- Logger
    log.info("get #{id}")
    self.inner.get(id)
  }
}

# a handler delegating suspend fns (suspend operations of a capability)
handler LoggingTcp(inner: use Tcp): Tcp {
  init(inner: use Tcp) { Self(inner: inner) }

  suspend fn read by self.inner.read
  suspend fn write by self.inner.write
  ...
}

# a handler delegating to a method of the value in a field (a method reference)
handler PostgresUsers(conn: Connection): Users {
  init { ... }

  fn find by self.conn.find_user
}

# a wrapper type delegating to a method of its field (a method reference)
impl Wrapper: Service {
  fn query by self.inner.query
}

# delegating to top-level functions (a function value)
impl MyFloat: Ord {
  fn compare by compare_my_float
}

impl User: Show {
  fn show by format_user
}
```

### Meaning

- Let p1, ..., pn be the parameters of the declaration: the function of the `trait` for an `impl`, the operation of the `effect` for a `handler`. For a trait function that takes `self`, p1 is `self`. For a `suspend` operation, `resume` is not among them.
- `fn name by e` is the fn whose body is one call with `e` as the callee. The call takes one of three disjoint forms, decided by `e`:
  1. **A method reference**: `e` is `recv.f`, and the method call `recv.f(...)` finds a function by (2), an fn of the module, or (3), a trait function, of the method lookup in `[type.rules]` (`recv` is not a capability value, and the head of its type is a named type or a type parameter; more than one candidate is E3110, as for the call). The body is `recv.f(q1, ..., qk)`, where q1, ..., qk are p1, ..., pn without `self`.
  2. **An operation**: `e` is `x.op`, where x is a capability value (`[effect.use]`). An effect alias is declared by a statement, so it cannot be x; a block that declares one and ends with `x.op` is a function value. The body is the operation call `x.op(p1, ..., pn)`.
  3. **A function value**: any other `e`. The body is `(e)(p1, ..., pn)`, a call of the function value of `e`. A field of function type ((1) of `[type.rules]`, such as `self.callback`) is in this form.
- In any other expression, a `recv.f` that is not a field ((2), (3)) is E3106 and is not a function value, so a method reference and a function value do not overlap.
- `e`, including the `recv` of a method reference and the `x` of an operation, is evaluated each time the fn is called. A method reference and an operation do not make a function value.
- **`self`**:
  - In a `handler`, `e` can refer to `self` (the capability of the handler, through which its fields are read), as an operation body can (`[effect.handler]`). In an inner handler, `self` is the inner handler itself, and the `self` of the outer handler cannot be referred to.
  - In an `impl`, `self` can be referred to only inside the `recv` of a method reference, when the trait function takes `self`. `self` anywhere else in `e` is E2108. An operation and a function value receive `self` as their first argument, so a `self` inside `e` would read as passing the same value twice (`fn run by self.callback` would be `self.callback(self, ...)`).
- `suspend fn name by e` in a `handler` is `suspend fn name(p1, ..., pn, resume) { resume(B) }`, where B is the call above.
  - `resume` is called directly, so the delegation itself does not add `Async` to the requirements `requires(H)` (`[effect.async]`). A delegation to an `@external suspend fn` adds `Async` through that call. A delegation to a suspend operation of `self.inner` adds nothing to requires(H) (`[effect.use]`): whether it suspends is decided by the handler that provides `self.inner`, whose with carries that handler's requirements.
  - When B fails or is interrupted, `resume` is not reached, and the error or the interruption propagates (`[dyn.suspend]`).
- An operation call follows the rules of `[effect.use]` as they are. Delegating to an operation of a capability held by `self` (`fn query by self.inner.query`) does not make its effect a requirement of the handler, as a body written `self.inner.query(...)` does not.

### Typing rules

- **A method reference and an operation**: the call of the body is checked as usual (`[type.rules]`, `[effect.use]`). The parameter types come from the declaration. A wrong number of arguments is E3101, and a type mismatch is E3001. For example, `fn compare by self.inner.compare` for `Ord.compare(self, other: Self)` is E3001: in `self.inner.compare(other)`, `other: Self` does not match `Inner`.
- **A function value**: `e` is checked with the expected type `fn(P1, ..., Pn) -> T fails E_decl uses R_decl`. For an `impl`, it is the type of the declaration with `Self` replaced by the implementing type, and P1 is `Self` for a function that takes `self`. For a `handler`, R_decl is left unconstrained: the R of the type of `e` is not limited by the expected type, and becomes the R of the body. By the rule for function values in `[type.rules]`, the parameter and result types MUST match, and E and R only need to be contained in those of the expected type. Another number of parameters (including omitting arguments with a function without parameters) and a type mismatch are E3001.
- **E and R**: the E and the R of the call and of the evaluation of `e` are those of the body, and are treated by the same rules as for any body.
  - In an `impl`, they MUST be within the range of `[trait.effects]`.
  - In a `handler`, E MUST be contained in the `fails` of the operation, and R goes into requires(H) (an operation of a capability held by `self` does not, as in `[effect.use]`). For an operation that is not `suspend`, the E4303 check applies as for any operation body.

### Formatter (`[fmt.decl]`)

- `fn name by expr` is put on one line when it fits in the line width (`[fmt.io]`).
- By `[lex.continuation]`, a line break right after `by` does not continue the line. So the formatter does not break right after `by`, as after the `=` of a binding and the `->` of an arm (`[fmt.wrap]`). An `expr` that does not fit is broken by the rules of `[fmt.wrap]` (before `.`, inside `(...)` or `{ ... }`, and so on).

## Diagnostics

- [ ] No diagnostic code is added. The existing diagnostics are used as follows.
  - A type mismatch is E3001. A wrong number of arguments of a method reference or an operation is E3101, and more than one candidate for a method reference is E3110.
  - Errors and effects beyond the range are the existing diagnostics (`[trait.effects]`, `[effect.handler]`, E4303).
  - A method or an operation that does not exist is E2102. A missing required method or operation, and a duplicate, are E3301, E2103, E4001 and E4002.
- [ ] E2108: `self` written on the right of `by` in an `impl`, where it cannot be used, has the message `` `self` cannot be used on the right of `by` here `` instead of `` `self` is only available in handlers, traits, and impls ``, and the help ``= help: write the parameters: `fn compare(self, other) { ... }` `` (with the name and the parameters of the function as the trait declares them).
- [ ] E4004: the help for a `by` form that lacks `suspend` is ``= help: write `suspend fn sleep by ...` `` (when it is extra, the help stays ``= help: remove `suspend` ``).
- [ ] E3106: its row says that a method reference on the right of `by` is not E3106.

## Compatibility

Purely an addition of syntax; nothing that compiles now changes.

- Every existing `impl` and `handler` compiles with the same meaning.
- `by` is already a contextual keyword (`[kw.contextual]`), and no existing syntax has `by` right after `fn lower_name` in `impl_item` or `handler_item`, so there is no conflict in the syntax.
- Being an addition, it can land in a patch release without first being an experimental feature (`docs/release.md`).

## Implementation

- `emela-syntax`: parse the form `fn name by expr` in `impl_item` and `handler_item`.
- `emela-resolve`: resolve the names in `by expr` (`self` in a `handler`, and `self` in the `recv` of a method reference of a method that takes `self` in an `impl`).
- `emela-types`: check `by expr` in the three forms when checking the methods of an `impl` and the operations of a `handler`. When `expr` is `recv.f`, check `recv` and whether the method lookup finds f by (2) or (3); if it does, check the method call. When it is `x.op` with x a capability value, check the operation call. Otherwise check `expr` with the function type of the declaration as the expected type, and report E2108 for `self` in an `impl`. Apply the checks of errors, effects and suspension (E4303) as for any body.
- `emela-lir` / `emela-codegen-*`: lowering to LIR turns a method reference into the direct call `M.f(recv, q1, ..., qk)`, an operation into the operation call, a function value into `fn name(p1, ..., pn) { (expr)(p1, ..., pn) }`, and a `suspend fn` of a handler into a body wrapped in `resume(...)`, which keeps the changes to the backends (JS, native, WASM) small.
- `emela-fmt` / `emela-lsp`: format `by expr`, and support completion, hover and go to definition in it.

## Alternatives

### 1. Delegating a whole `type`, `enum`, `error`, `impl` or `handler` (including a handler member)

Delegating a type declaration, an `impl` or a `handler` as a whole (`impl MyDate: Show by self.inner`, `handler LoggingRepo(inner: use Repo): Repo by self.inner { ... }`), and delegating a handler member as a whole (`handler Open by ...`), were considered. They are not taken here, for these reasons.

- **Forwarding is not open recursion**: delegating everything and overriding some methods looks like inheritance, but the calls inside the delegate (`self.inner`) call the delegate's own methods, not the overriding ones (plain forwarding). What the reader expects and what happens diverge easily.
- **Implicit inheritance hides the reach of a change**: when a method, an operation or a default implementation is added to the delegated `trait` or `effect`, behavior is taken over without intent, and which operation is forwarded where becomes hard to follow from the declaration.
- **The order of introduction**: choosing whole delegation has value of its own (for the expression problem), but it is safer to settle `by` at the level of one function first, whose meaning is closed within one method. If whole delegation comes later, it can be built on function-level `by`, which is what it expands to for each method.

### 2. `=` (`fn compare = compare_my_float`)

`=` instead of `by` was considered. No `fn` declaration uses `=` (`[grammar.decl]`), and `=` is used for bindings, `const` and named with items. `by` is already a contextual keyword in `[effect.label]`, where it means "plugging in the provider", which fits delegation.

### 3. A value (`self.inner`) or a callee on the right

Writing the value to delegate to (an object or a record) for a single function, as in `fn show by self.inner`, was considered. Making the right side a callee (a method reference, an operation or a function value) covers all of these with one syntax:

- delegating to an operation of a capability (`fn query by self.inner.query`)
- delegating directly to an external function (`fn info by console_log` and `suspend fn sleep by sleep_milliseconds` in a `handler`)
- delegating to a method of the value in a field (`fn query by self.inner.query` in an `impl` or a `handler`)
- delegating directly to a top-level function (`fn compare by compare_my_float` in an `impl`)

If a projection to a value (`by self.inner`) and a delegation to a callee shared the same `by`, the meaning of the right side could not be told without its type. So function-level `by` takes only a callee on the right.

### 4. Only function values on the right in a `handler`

Making `fn name by e` in a `handler` always `(e)(p1, ..., pn)`, a call of a function value, was considered. A method of the value in a field that is not a capability (`by self.conn.find_user`) would then be E3106, unlike in an `impl`. That a delegation to an operation of a capability held by `self` (`by self.inner.query`) adds no requirement would also need a rule of its own, apart from the call of an operation through `self` in `[effect.use]`. With the same forms of call in `impl` and `handler`, both follow from the existing rules.

### 5. A function type with `resume` on the right of a `suspend fn` (`fn(P..., fn(T) -> ()) -> ()`)

Since the implementation of a `suspend fn` receives `resume` last, requiring a function type with `resume` on the right was considered. The type of a `suspend` operation of a capability (`self.inner.read` and so on) has no `resume` (`[effect.use]`), so the most common delegation, to `self.inner`, could not be written. Passing `resume` as an argument would also always add `Async` to the requirements (`[effect.async]`). A low-level implementation that passes `resume` to a callback is written with an ordinary `{ ... }`, so `suspend fn name by expr` takes the function type of the declaration and wraps the call in `resume(...)`.

### 6. Omitting the arguments with a function without parameters (`|| hoge()`)

Allowing `|| hoge()`, which ignores `self` and every argument and calls another function, was considered. Emela has no other rule that drops arguments implicitly, and it would add an exception to the matching of types. A function that does not use its arguments says so (`|_| hoge()`), which is more consistent, and the omission can be added later without breaking anything. This proposal requires the types to match exactly.

### 7. A parameter `self` in an anonymous function on the right of `by` in an `impl` (`fn compare by |self, other| ...`)

A function value cannot refer to `self` inside `e`, so allowing an anonymous function that receives `self`, `|self, other| ...`, on the right of `by` only was considered. Only the fns of traits and impls can take `self` as a parameter (`[trait.decl]`, E2108), and this would be an exception to that. `fn compare by |self, other| e` is another way of writing `fn compare(self, other) { e }`, and does not serve the motivation of this proposal, which is to avoid repeating the parameters. An anonymous function can use other names (`|a, b| ...`). This is not taken here; it can be added later without breaking anything.

### 8. `by expr` for the default implementations of traits and for top-level fns

A default implementation in a `trait` and an ordinary top-level `fn` declare their own parameter lists and signatures. The motivation, avoiding the repetition of the parameter list that the declaration already has, does not apply to them as it does to `impl` and `handler`. This proposal is limited to the inside of `impl` and `handler`.

## Prior art

- **Method-level forwarding**:
  - **Rust RFC 3530 (`fn_delegation`, not yet accepted)**: designed bottom-up from forwarding single functions (`reuse Trait::method { self.inner }`) rather than whole delegation, as the base for renaming and for delegating blocks later. It is being implemented in nightly as `fn_delegation`.
  - **Point-free method bindings in Haskell type class instances**: `instance Ord T where compare = compareT` gives an existing function value as the implementation of a method without listing parameters.
- **`by`-based delegation**:
  - **Kotlin interface delegation (`class A(inner: T) : I by inner`)**: `by` names the delegate. When whole delegation is combined with overriding some methods, the calls inside the delegate do not go through the overriding methods (the `self` problem of forwarding).
- **Selective forwarding for composition**:
  - **The `export` clause of Scala 3**: `export db.{query, connect as open}` forwards chosen members of an inner component explicitly, without inheritance (and does not implicitly override existing concrete members).
- **Coercion-based instance derivation**:
  - **`DerivingVia` in Haskell (Baldur Blöndal, Andres Löh, Ryan Scott, Haskell '18, "Deriving Via: or, How to Turn Hand-Written Instances into an Anti-Pattern")**: reuses a type class implementation through another type with the same run-time representation (`Coercible`), another approach to whole delegation for wrapper types.
- **Forwarding and delegation (the `self` problem)**:
  - **Henry Lieberman (OOPSLA '86), "Using Prototypical Objects to Implement Shared Behavior in Object Oriented Systems"**: distinguishes delegation, which keeps the original receiver `self`, from plain forwarding, where the delegate becomes the new `self`. This is the theoretical background for not combining whole delegation with overriding here.

## Open questions

## Decision

A method of an impl or an operation of a handler that only forwards had to write its parameters three times, in the declaration, the implementation and the call, and every forwarding implementation had to be rewritten when the declaration gained or reordered a parameter. fn name by e takes the parameters from the declaration and makes the body one call with e as the callee, so its meaning is that of the call e(p1, ..., pn) and follows the existing rules for method calls, operation calls and function values; suspend fn name by e wraps the call in resume, so the delegation adds no Async. A method reference (self.conn.find_user) is accepted on the right of by only, since a callee written there is always called and makes no function value; it is evaluated at each call, and a later proposal that makes method references values elsewhere keeps that. Allowing only function values on the right was rejected, because a method of a field could then be delegated in an impl but not in a handler. Delegating a whole type, impl or handler was rejected, because a delegate's calls to its own methods would not reach the overriding ones, and a method added to the trait or effect would be taken over without intent; delegation starts at a single function, on which whole delegation can be built later.
