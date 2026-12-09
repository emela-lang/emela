---
title: Postfix ? and ! operators between values and fails
authors: [somnicattus]
status: draft
issue:
touches: [glossary.terms, intro.experimental, kw.non-keyword, grammar.expr, fn.operator, error.decl, error.fail, error.escape, error.not, type.rules, trait.derive, trait.builtin, lib.prelude, lib.api-rules, api.prelude, api.result (new), api.std.dynamic.number, fn.loop, dyn.order, diag.list, fmt.space]
requires: []
related: [escape-wildcard-arm, method-call]
---

# Postfix `?` and `!` operators between values and fails

## Summary

Adds postfix `!`, the divert operator (converting `Option`, `Result`, and `Bool` values into `fails` via `match` and `fail`), and postfix `?`, the rejoin operator (converting a single convertible error of an expression via `escape`: an error that derives the built-in marker trait `EscapeToResult` into `Result`, `AbsentError` into `Option`, and `AssertionError` into `Bool`), together with a minimal Prelude `Result[A, E]` type and Prelude error types `AbsentError` and `AssertionError`. No new control-flow exit path, run-time change, associated types, or higher-kinded types are introduced. The feature lands as the experimental feature `option-error-operators` (`[intro.experimental]`).

## Motivation

### 1. Avoiding parallel API variants that differ only in how failure is reported

Emela does not allow punctuation in identifiers (`[lex.name]`), and its standard library avoids providing duplicate APIs for absence versus failure (`[lib.api-rules]`): malformed input raises an error (`Int.parse(s) -> Int fails ParseError`), and absence returns `Option` (`List.find`). When a caller needs the other representation, it converts explicitly.

Today, collecting failures as values or combining several `Option` values requires boilerplate (in the examples below, `users.find(id)`, `items.find(item_id)`, and `coupons.find(coupon_id)` are illustrative domain lookup functions returning `Option`):

```emel
# Today: no Result type; define a local enum and wrap with escape
enum Parsed { Valid(Int), Invalid(ParseError) }
results = strings.map(|s| {
  Valid(Int.parse(s)) escape {
    ParseError(input:) -> Invalid(ParseError(input:))
  }
})

# Today: combine two Option values into one Option
final_price = items.find(item_id) |> Option.and_then(|item| {
  coupons.find(coupon_id) |> Option.map(|coupon| item.price - coupon.discount)
})
```

### 2. Symmetric conversion with `!` and `?`

With postfix `!` on values and postfix `?` on expressions, standard library APIs stay single-variant while callers convert locally. Because both operators apply to expressions rather than lifting function values, named arguments, method calls, and blocks work without extra rules:

```emel
# fails -> Result (collect failures without losing error details)
res = Int.parse(s)?
results = strings.map(|s| Int.parse(s)?) # List[Result[Int, ParseError]]
errors = results.filter_map(Result.err)

# Option -> fails
user = users.find(id)! # User fails AbsentError

# Result -> fails (lossless round-trip back to the original error)
nums = results.map(|r| r!) # List[Int] fails ParseError

# Combine multiple Option values (! diverts each absence, ? rejoins them as one Option)
city = { users.find(id)!.profile!.address!.city }? # Option[String]
final_price = {
  item = items.find(item_id)!
  coupon = coupons.find(coupon_id)!
  item.price - coupon.discount
}? # Option[Int]

# Bool <-> () fails AssertionError
# check: fn(Input) -> () fails AssertionError
inputs.each(|x| is_valid(x)!) # () fails AssertionError
valid_inputs = inputs.filter(|x| check(x)?)

# Contextual error conversion uses existing escape
user = users.find(id)! escape { AbsentError -> fail NotFound(id:) }
```

### 3. Preventing accidental swallowing of unrelated errors

An operator that unconditionally turns every error into a value would silently swallow failures that should propagate (such as `DbError`). Permitting `?` only on `AbsentError`, `AssertionError`, and errors that opt in via `derive EscapeToResult`, and only when exactly one such concrete tag is present, keeps unrelated errors propagating safely:

```emel
# find_user: fn(Int) -> Option[User] fails DbError
# ? converts AbsentError; DbError does not derive EscapeToResult
user_name = {
  user = find_user(id)! # fails DbError | AbsentError
  user.name
}? # Option[String] fails DbError
```

## Proposal

### Syntax

Add postfix `?` and `!` to `postfix` in `[grammar.expr]` (Rank 1 in `[fn.operator]`):

```ebnf
postfix = primary { "(" [ args ] ")" | "." lower_name | "." type_name "(" [ args ] ")" | "?" | "!" }
```

- Because `block` is a `primary`, `{ ... }?` and `{ ... }!` parse without additional grammar rules.
- Unary `!x` (Rank 2), comparison operators (Rank 5), and pipe `|>` (Rank 8) bind more loosely than `postfix` (Rank 1). Therefore `!flag_opt!` parses as `!(flag_opt!)`, `count > 0!` parses as `count > (0!)`, and `s |> Int.parse?` parses as `s |> (Int.parse?)`. To apply `!` to a negated or compared `Bool`, or `?` to a pipe expression, enclose the operand in parentheses: `(!is_empty)!`, `(count > 0)!`, `(s |> Int.parse)?`. Conversely, `users.find(id)! |> format_user` parses as `(users.find(id)!) |> format_user`.
- `x == opt!` parses as `x == (opt!)`, not `(x == opt)!`. Both operands of a comparison have the same type, so for `opt: Option[A]` the first reading needs `x: A` and the second `x: Option[A]`: unless an operand has type `Never` (and its evaluation does not complete), at most one of them is well typed, so a comparison that compiles has only one possible reading. The same holds for `Result` and `Bool`, and for `?`: `x == e?` needs `x` to have the type that `?` produces (such as `Result[A, T]`), and `(x == e)?` needs `x: A`. When the written form is a type mismatch (`x == opt!` with `x: Option[Int]`), the help of E3001 suggests `(x == opt)!`.
- No space is placed before postfix `?` or `!` (`[fmt.space]`).
- A line break MUST NOT precede postfix `?` or `!`: `?` and `!` are not added to the continuation tokens of `[lex.continuation]`. A `!` at the start of a line always starts a new statement with unary logical negation.

### Meaning

`!` (divert, value to `fails`) and `?` (rejoin, expression `fails` to value) form a symmetric pair (`x!? == x` for `Option` and `Bool`, and for `Result[A, F]` when `F` derives `EscapeToResult`) over the three built-in two-branch sum types covering whether the success and failure branches carry data (`1 + E` is covered by `Result[(), E]`):

| | Failure carries data (`E`) | Failure carries no data (`()`) |
|---|---|---|
| **Success carries data (`A`)** | `Result[A, E]` | `Option[A]` |
| **Success carries no data (`()`)** | `Result[(), E]` | `Bool` |

The names say where the absence of a value (`None`, `False` or `Err(e)`) ends. A value of one of these types holds its absence as data, on the path of normal completion. `!` diverts the absence out of that path into `fails`, where it becomes a branch of control flow, and `?` rejoins such a branch, a convertible error in `fails`, to normal completion as data, whether postfix `!` or a failing call raised it. Neither changes what it moves: `AbsentError` and `AssertionError` have no fields, so they carry in `fails` exactly what `None` and `False` carry as values (nothing), and `Err(e)` and the raised `e` carry the same `e`. This is why `x!?` gives back `x`.

#### `!` (divert: value to `fails`)

In this proposal, `!` applies to the built-in types `Option[A]`, `Result[A, E]`, and `Bool` (generalizing to user-defined types requires associated types and is left for future work).

Two fieldless error types are added to the Prelude (`[lib.prelude]`, `[api.prelude]`):

```emel
error AbsentError derive Eq, Show
error AssertionError derive Eq, Show
```

For an expression `expr` of type `Option[A]`, `Result[A, E]`, or `Bool`, `expr!` evaluates `expr` and either produces the inner value or fails with the corresponding error:

```emel
# Option[A] -> A fails AbsentError
expr match {
  Some(v) -> v
  None    -> fail AbsentError
}

# Result[A, E] -> A fails E
expr match {
  Ok(v)  -> v
  Err(e) -> fail e
}

# Bool -> () fails AssertionError
expr match {
  True  -> ()
  False -> fail AssertionError
}
```

On `Never`, `expr!` evaluates to `Never` without adding any error to `E`.

`expr!` evaluates `expr` and then matches on its value (`[dyn.order]`). So the operand of `!` is not a tail position (`[fn.loop]`): in a loop expression `loop go(..) { .. }`, `go(..)!` is E3111, as `go(..) + 1` is.

#### `?` (rejoin: expression `fails` to value)

One built-in marker trait, `EscapeToResult`, is added to the Prelude (`[trait.builtin]`, `[trait.derive]`). It has no methods, MUST NOT be implemented with `impl` (E3312), and MAY be attached only via `derive` on an `error` declaration (E3313):

```emel
error MyParseError(input: String) derive Show, EscapeToResult
```

The convertible errors are `AbsentError` and `AssertionError` of the Prelude and the error types that derive `EscapeToResult`. `AbsentError` and `AssertionError` derive no trait: `?` converts them by a built-in rule. Any other error converts only to `Result`, and only when it derives `EscapeToResult`, so `?` never discards the fields of an error.

When the error set `E` of `expr` contains exactly one concrete convertible tag `T`, `expr?` evaluates `expr` and catches only `T` as an `escape` expression (`[error.escape]`). All other tags in `E` propagate unchanged, defects and interruptions are not caught, and nothing is removed from opaque error set variables.

- `T` derives `EscapeToResult`: evaluates to `Ok(v)` on normal completion, or `Err(e)` where `e` is the raised `T` value (for example, for `ParseError(input:)` this is equivalent to `Ok(expr) escape { ParseError(input:) -> Err(ParseError(input:)) }`).
- `T` is `AbsentError`: evaluates to `Some(v)` on normal completion, or `None` when `AbsentError` is raised (`Some(expr) escape { AbsentError -> None }`).
- `T` is `AssertionError` (when `expr` has type `()` or `Never`): evaluates to `True` on normal completion, or `False` when `AssertionError` is raised:
  ```emel
  {
    expr
    True
  } escape {
    AssertionError -> False
  }
  ```

`expr?` is evaluated as the escape around `expr` shown above (`[dyn.order]`). So the operand of `?` is not a tail position (`[fn.loop]`): `go(..)?` in a loop expression is E3111, as a call inside the target of an `escape` is, and the linter treats a call there as a call inside the target of an escape.

Matching a non-`pub` error with postfix `?` counts as a requirement of its derived `EscapeToResult` for `W3301` (`[trait.derive]`). W3301 reports a derived implementation of a non-`pub` type that nothing requires, with the help to remove it from `derive`; for a non-`pub` `error Invalid(input: String) derive Show, EscapeToResult` matched only by `validate(s)?` (where `validate` fails `Invalid`), it would otherwise suggest removing `EscapeToResult`, and removing it makes that `?` E3205.

Initial standard library derivations of `EscapeToResult` (limited to pure input parsing or conversion errors that are raised as a single error):

- `ParseError` (`[api.prelude]`)
- `OutOfRange` (`[api.std.dynamic.number]`)

`SyntaxError` and `DecodeError` are not included initially because `Std.Json.decode` (`[api.std.json]`) raises `SyntaxError | DecodeError` together, which would make `Json.decode(text)?` ambiguous. `InvalidUrl` is not included because `Std.Http.send` (`[api.std.http]`) raises it alongside I/O errors.

#### `Result[A, E]` (`core/result.emel`, `[api.result]`)

`enum Result[A, E] { Ok(A), Err(E) }` and its constructors `Ok` and `Err` are added to the Prelude (`[lib.prelude]`, `[kw.non-keyword]`, `[api.prelude]`).

- The second type argument `E` MUST be a single error type (instantiating it with a non-error type is E3202, `[error.fail]`). Writing a type parameter as the second type argument of `Result` (`Result[A, E]`) infers that type parameter as a single error type, even when it does not appear in a `fails` clause. This prevents non-`error` failure representations such as `Result[Int, String]` and keeps `Result` strictly paired with `fails`.
- Standard library APIs continue to use `fails` rather than returning `Result` (`[lib.api-rules]`). `Result` exists for holding and collecting failures locally via `?`.
- The `Result` module provides only the minimal conversion, extraction, and predicate functions (it intentionally omits `map`, `and_then`, and `map_err`):
  - `ok[A, E](r: Result[A, E]) -> Option[A]`
  - `err[A, E](r: Result[A, E]) -> Option[E]`
  - `or[A, E](r: Result[A, E], default: A) -> A`
  - `is_ok[A, E](r: Result[A, E]) -> Bool`
  - `is_err[A, E](r: Result[A, E]) -> Bool`
- `Result` implements `Eq`, `Ord`, and `Show` when both `A` and `E` do (`impl Result[A: Eq, E: Eq]: Eq`, `impl Result[A: Ord, E: Ord]: Ord`, `impl Result[A: Show, E: Show]: Show`). `Ord` orders `Ok(_) < Err(_)` (declaration order, comparing contents for the same variant), and `Show` writes `Ok(1)` and `Err(ParseError(input: "a"))`.

### Typing rules

1. **`expr!`**:
   - If `expr : Option[A] fails E uses R`, then `expr! : A fails E | AbsentError uses R`.
   - If `expr : Result[A, F] fails E uses R`, then `expr! : A fails E | F uses R`.
   - If `expr : Bool fails E uses R`, then `expr! : () fails E | AssertionError uses R`.
   - If `expr : Never fails E uses R`, then `expr! : Never fails E uses R` (nothing is added to `E`).
   - Any other type is a compile error (`E3204`). If the type of `expr` is still an undetermined type variable after inference of the enclosing definition finishes, it is also `E3204`.

2. **`expr?`**:
   - Let `expr : A fails E uses R`.
   - Let `S` be the set of concrete convertible error tags in `E` (`AbsentError`, `AssertionError`, and tags that derive `EscapeToResult`). Opaque error set variables and single-error type parameters are not included in `S`.
   - `EscapeToResult` MAY appear as a trait bound on ordinary type parameters (restricting them to single error types that satisfy it), and MUST NOT be placed on error set or effect set type parameters (`E3314`). Because `?` matches only concrete tags, `f()?` inside a generic function with `[E: EscapeToResult]` is not supported in this proposal.
   - If `|S| == 1` (`S = {T}`), `T` is removed from `E` and the result type is:
     - `Result[A, T]` when `T` derives `EscapeToResult`;
     - `Option[A]` when `T` is `AbsentError`;
     - `Bool` when `T` is `AssertionError`, requiring `A` to be `()` or `Never` (`E3207` otherwise).
   - If `|S| == 0` (including when `E` contains only opaque set variables), it is a compile error (`E3205`).
   - If `|S| >= 2`, it is a compile error (`E3206`), advising the use of `escape`.

## Diagnostics

- [ ] `E3001` (existing): when prefix `!` receives `()` produced by a postfix `!` (as in `!(flag!)`), add a help suggesting `(!flag)!`; when the right operand of a comparison is a postfix `!` or `?` expression and the comparison is a type mismatch (as in `x == opt!` with `x: Option[Int]`), add a help suggesting `(x == opt)!`
- [ ] `E3202` (existing): also reported when the second type argument of `Result` is not a single error type
- [ ] `E3204`: operand of `!` is not `Option`, `Result`, `Bool`, or `Never` (with a help suggestion to add parentheses when `!` appears on the right-hand side of a comparison such as `count > 0!`)
- [ ] `E3205`: operand of `?` has no concrete convertible error in its error set (`AbsentError`, `AssertionError`, or an error that derives `EscapeToResult`)
- [ ] `E3206`: operand of `?` has two or more concrete convertible errors (ambiguous; suggests `escape`)
- [ ] `E3207`: operand of `?` whose matched error is `AssertionError` does not have type `()` or `Never`
- [ ] `E3312` (existing): `impl` of `EscapeToResult`
- [ ] `E3313`: `derive EscapeToResult` on a declaration other than `error`
- [ ] `E3314`: `EscapeToResult` placed as a bound on an error set or effect set type parameter
- [ ] `E3111` (existing): a call to the name of a loop expression in the operand of postfix `!` or `?`, with a label that names the operator

## Compatibility

- `?` is currently unused in expressions, and `!` is only a prefix unary operator (`[grammar.expr]`). Not adding `?` or `!` to `[lex.continuation]` guarantees that a leading `!x` on a new line keeps its current meaning.
- Enabling `option-error-operators` adds `Result`, `Ok`, `Err`, `AbsentError`, `AssertionError`, and `EscapeToResult` to the Prelude. Existing code that defines any of those names shadows the Prelude entry and receives `W2102`.
- `Option.or_fail` (`[api.option]`) stays unchanged and coexists with `!`.
- Introducing `Result[A, E]` revises `[error.not]`.
- Because `!` targets built-in types and `?` uses a built-in marker trait via `derive` and built-in rules for two Prelude errors, no associated types or higher-kinded types are introduced.
- The feature lands behind `--experimental-option-error-operators` (`[intro.experimental]`).
- Open proposals that use `?`:
  - `option-type-suffix` (#989) writes `T?` for `Option[T]` in type positions. It does not conflict lexically, because that `?` follows a type and this one follows an expression, but it keeps the sentence "there is no `?` operator" in `[error.not]` and adds one to its new section; whichever of the two lands later revises those sentences. Under both proposals, `T?` always means `Option[T]`, while `expr?` has type `Result`, `Option`, or `Bool` depending on the matched error.
  - `predicate-function-names` (#619) allows `?` at the end of a function name. It conflicts lexically with this proposal on `foo?`, which this proposal reads as the name `foo` followed by postfix `?` (`[lex.name]` stays unchanged).

## Implementation

- Lexer and parser: add postfix `?` and `!` to `postfix` in `[grammar.expr]`.
- Type checker: check `!` against `Option`, `Result`, `Bool`, and `Never`; treat the operands of `!` and `?` as positions that are not tail positions for E3111; check `?` by counting concrete convertible tags in `E` and verifying `()` / `Never` for `AssertionError`; infer type parameters written as the second argument of `Result` as single error types and enforce single-error-type instantiation (`E3202`); enforce `derive` rules for `EscapeToResult` and count `?` uses for `W3301`.
- Lowering: desugar `expr!` to `match` + `fail` and `expr?` to `escape`. No target-specific run-time changes are required for JS, native, or WASM.

## Alternatives

1. **Lifting function values (`f!` / `f?`, enabling point-free `strings.map(Int.parse?)`)**:
   - Rejected because lifting function values introduces five separate complications: named arguments (`[fn.args]` gives function values no parameter names), method calls (`s.parse?()`), unresolvable ambiguity on higher-order failing expressions (`get_parser(fmt)?` where both the call and the returned function fail, which parentheses cannot disambiguate), evaluation timing of the function expression before closure creation, and polymorphism when lifting generic functions (`List.get!`).
   - Restricting `!` to values and `?` to expressions avoids all five, while `strings.map(|s| Int.parse(s)?)` remains concise.
2. **Contextual error syntax `expr!(Err)`**:
   - Rejected because `opt!(1)` on `Option[fn(Int) -> Int]` is ambiguous between calling the unwrapped function and supplying an error value, and it duplicates `escape`.
3. **Function-level early return for `?`**:
   - Rejected because Emela has no `return` (`[kw.future]`), adding a second exit path besides `fail` is a major control-flow change, and early return cannot be used inside functions whose return type is not `Option` or `Result`.
4. **Optional chaining (`x?.foo`)**:
   - Rejected because auto-flattening nested `Option[Option[T]]` breaks parametricity in generic functions, and extending it to user-defined types requires higher-kinded types. Multi-step `Option` composition is already handled by `{ ... }?` with `!`.
5. **Catching every error unconditionally (`escape { _ -> None }`)**:
   - Rejected because it silently swallows unrelated errors such as `DbError`.
6. **Alternative ASCII symbols or keywords**:
   - Other ASCII symbols are opaque; keywords offer little brevity over `escape` and `Option.or_fail`.
7. **Adding source-location fields to `AbsentError` / `AssertionError`**:
   - Rejected because tracking failure locations is a general concern for all errors, not specific to `Option` or `Bool`, and fieldless tags keep `escape { AbsentError -> ... }` concise.
8. **`EscapeToOption` and `EscapeToBool` for other errors**:
   - Two more marker traits would let any other error convert to `Option` or `Bool` with `?`, as `AbsentError` and `AssertionError` do by the built-in rule.
   - Rejected because a function whose failure is meant to become `None` or `False` can return `Option` or `Bool` instead of failing; raising an error only for `?` to turn it back into a value adds a step and discards the error's fields. The remaining use, leaving a block early, also needs to carry a value of the success type, which is a separate mechanism for a separate proposal.
   - Without them, no rule is needed for an error that derives two of the traits, and two tags that convert to the same type cannot occur together: `AbsentError` is the only tag that converts to `Option`, and `AssertionError` the only one that converts to `Bool`. So whether `?` should catch several such tags at once does not arise.
9. **Other names for the operators**:
   - `fail` / `escape` operator: these are already the names of the constructs that the operators expand to, so a sentence about the expansion becomes ambiguous ("the `fail` operator expands to a `fail`").
   - `unwrap` / `wrap` operator: suggests that `!` always produces a value, while it may fail.
   - `require` / `attempt` operator: names the intent at the use site (`!` requires the value to be present, and `?` attempts the expression). It does not extend to operators that give their own replacement for the absence, such as a fallback value or a given error (#1052): a "binary require" says nothing about what replaces the absence. `divert` / `rejoin` name the path where the absence ends, which a given replacement does not change.
   - `reflect` / `reify` operator: names the conversion between control flow and data that `!` and `?` perform, but does not say which way the absence goes to a reader without that background.
   - `match-fail` / `escape-wrap` operator: names the expansion rather than what the operator does to the absence.
   - `merge` for `?`: `[glossary.terms]` already uses merge for `L by E`.

## Prior art

- **Converting a throwing expression into an optional value** (Swift `try?`): converts a failing expression into `Optional` by catching every error into `nil`, whereas `?` here catches only a single convertible concrete error tag and preserves unrelated errors.
- **Postfix `!` for unwrapping or asserting presence** (Swift `opt!` / `try!`, Kotlin `!!`, TypeScript `!`): crashes or throws an unchecked exception on failure, whereas `!` here raises a checked error in `fails`.
- **Function-level early return with postfix `?`** (Rust `?`): propagates failure upward out of the enclosing function via the `Try` trait, the opposite direction of `?` here.
- **Distinguishing absence and failure with `?` and `!` in types** (Zig `?T` and `!T`): uses `?` for optional values and `!` for error unions at the type level.
- **Trailing `!` for failing variants in naming conventions** (Elixir, Ruby): marks functions that raise on failure rather than returning a tagged value; this proposal avoids duplicate names by using postfix operators instead.

## Open questions

- **Names of the Prelude default error types**:
  - This proposal uses `AbsentError` and `AssertionError` (meaning-based). Because `Std.Dynamic.Presence` defines a constructor `Absent` (`[api.std.dynamic.presence]`) and `assert` raises a defect rather than an error (`[test.assert]`), whether to use the constructor-based pair `NoneError` and `FalseError` instead.
  - For the meaning-based pair: an error names what went wrong rather than the value that was produced instead, so `fails AbsentError` and a diagnostic naming `AbsentError` read as a description of the failure, and `users.find(id)!` raising `AbsentError` describes itself.
- **Future extensions (out of scope for this proposal)**:
  - Extending `!` to user-defined types (requires associated types) and `?` to user-defined container types (requires higher-kinded types or generic associated types).
  - Supporting `f()?` inside generic functions with `[E: EscapeToResult]` bounds by carrying the error tag identity in the trait dictionary.
  - Constrained polymorphic error handlers (e.g., logging all remaining errors that satisfy `Show`), which need trait bounds on error set type parameters and run-time dispatch (`[open.list]` #30 asks the corresponding question for effect set type parameters).

## Decision

