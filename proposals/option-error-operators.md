---
title: Postfix ? and ! operators between values and fails
authors: [somnicattus]
status: draft
issue:
touches: [intro.experimental, kw.non-keyword, grammar.expr, fn.operator, error.decl, error.fail, error.escape, error.not, type.rules, trait.derive, trait.builtin, lib.prelude, lib.api-rules, api.prelude, api.result (new), api.std.dynamic.number, diag.list, fmt.space]
requires: []
related: [escape-wildcard-arm, method-call]
---

# Postfix `?` and `!` operators between values and fails

## Summary

Adds postfix `!` (converting `Option`, `Result`, and `Bool` values into `fails` via `match` and `fail`) and postfix `?` (converting a single concrete `EscapeTo*`-derived error of an expression into `Result`, `Option`, or `Bool` via `escape`), together with a minimal Prelude `Result[A, E]` type and Prelude error types `AbsentError` and `AssertionError`. No new control-flow exit path, run-time change, associated types, or higher-kinded types are introduced. The feature lands as the experimental feature `option-error-operators` (`[intro.experimental]`).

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

# Combine multiple Option values (! to lift, ? to return to Option)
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

An operator that unconditionally turns every error into a value would silently swallow failures that should propagate (such as `DbError`). Requiring errors to opt in via `derive EscapeTo*` and permitting `?` only when exactly one opted-in concrete tag is present keeps unrelated errors propagating safely:

```emel
# find_user: fn(Int) -> Option[User] fails DbError
# AbsentError derives EscapeToOption; DbError does not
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
- No space is placed before postfix `?` or `!` (`[fmt.space]`).
- A line break MUST NOT precede postfix `?` or `!`: `?` and `!` are not added to the continuation tokens of `[lex.continuation]`. A `!` at the start of a line always starts a new statement with unary logical negation.

### Meaning

`!` (reflect, value to `fails`) and `?` (reify, expression `fails` to value) form a symmetric pair (`x!? == x`) over the three built-in two-branch sum types covering whether the success and failure branches carry data (`1 + E` is covered by `Result[(), E]`):

| | Failure carries data (`E`) | Failure carries no data (`()`) |
|---|---|---|
| **Success carries data (`A`)** | `Result[A, E]` | `Option[A]` |
| **Success carries no data (`()`)** | `Result[(), E]` | `Bool` |

#### `!` (value to `fails`)

In this proposal, `!` applies to the built-in types `Option[A]`, `Result[A, E]`, and `Bool` (generalizing to user-defined types requires associated types and is left for future work).

Two fieldless error types are added to the Prelude (`[lib.prelude]`, `[api.prelude]`):

```emel
error AbsentError derive Eq, Show, EscapeToOption
error AssertionError derive Eq, Show, EscapeToBool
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

#### `?` (expression `fails` to value)

Three built-in marker traits (`EscapeToResult`, `EscapeToOption`, and `EscapeToBool`) are added to the Prelude (`[trait.builtin]`, `[trait.derive]`). They have no methods, MUST NOT be implemented with `impl` (E3312), and MAY be attached only via `derive` on an `error` declaration. Matching a non-`pub` error with postfix `?` counts as a requirement of its derived `EscapeTo*` trait for `W3301` (`[trait.derive]`):

```emel
error MyParseError(input: String) derive Show, EscapeToResult
```

When the error set `E` of `expr` contains exactly one concrete error tag `T` that satisfies one of `EscapeToResult`, `EscapeToOption`, or `EscapeToBool`, `expr?` evaluates `expr` and catches only `T` as an `escape` expression (`[error.escape]`). All other tags in `E` propagate unchanged, defects and interruptions are not caught, and nothing is removed from opaque error set variables.

- `EscapeToResult`: evaluates to `Ok(v)` on normal completion, or `Err(e)` where `e` is the raised `T` value (for example, for `ParseError(input:)` this is equivalent to `Ok(expr) escape { ParseError(input:) -> Err(ParseError(input:)) }`).
- `EscapeToOption`: evaluates to `Some(v)` on normal completion, or `None` when `T` is raised (for example, for `AbsentError`: `Some(expr) escape { AbsentError -> None }`).
- `EscapeToBool` (when `expr` has type `()` or `Never`): evaluates to `True` on normal completion, or `False` when `T` is raised (for example, for `AssertionError`):
  ```emel
  {
    expr
    True
  } escape {
    AssertionError -> False
  }
  ```

Initial standard library derivations (limited to pure input parsing or conversion errors that are raised as a single error):

- `ParseError` (`[api.prelude]`): `EscapeToResult`
- `AbsentError` (`[api.prelude]`): `EscapeToOption`
- `AssertionError` (`[api.prelude]`): `EscapeToBool`
- `OutOfRange` (`[api.std.dynamic.number]`): `EscapeToResult`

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
   - Let `S` be the set of concrete error tags in `E` that satisfy `EscapeToResult`, `EscapeToOption`, or `EscapeToBool`. Opaque error set variables and single-error type parameters are not included in `S`.
   - `EscapeToResult`, `EscapeToOption`, and `EscapeToBool` MAY appear as trait bounds on ordinary type parameters (restricting them to single error types that satisfy the trait), and MUST NOT be placed on error set or effect set type parameters (`E3315`). Because `?` matches only concrete tags, `f()?` inside a generic function with `[E: EscapeToResult]` is not supported in this proposal.
   - If `|S| == 1` (`S = {T}`), `T` is removed from `E` and the result type is:
     - `Result[A, T]` when `T` satisfies `EscapeToResult`;
     - `Option[A]` when `T` satisfies `EscapeToOption`;
     - `Bool` when `T` satisfies `EscapeToBool`, requiring `A` to be `()` or `Never` (`E3207` otherwise).
   - If `|S| == 0` (including when `E` contains only opaque set variables), it is a compile error (`E3205`).
   - If `|S| >= 2`, it is a compile error (`E3206`), advising the use of `escape`.

## Diagnostics

- [ ] `E3001` (existing): when prefix `!` receives `()` produced by a postfix `!` (as in `!(flag!)`), add a help suggesting `(!flag)!`
- [ ] `E3202` (existing): also reported when the second type argument of `Result` is not a single error type
- [ ] `E3204`: operand of `!` is not `Option`, `Result`, `Bool`, or `Never` (with a help suggestion to add parentheses when `!` appears on the right-hand side of a comparison such as `count > 0!`)
- [ ] `E3205`: operand of `?` has no concrete error in its error set that satisfies `EscapeToResult`, `EscapeToOption`, or `EscapeToBool`
- [ ] `E3206`: operand of `?` has two or more concrete errors that satisfy `EscapeTo*` (ambiguous; suggests `escape`)
- [ ] `E3207`: operand of `?` whose matched error satisfies `EscapeToBool` does not have type `()` or `Never`
- [ ] `E3312` (existing): `impl` of `EscapeToResult`, `EscapeToOption`, or `EscapeToBool`
- [ ] `E3313`: `derive EscapeToResult`, `EscapeToOption`, or `EscapeToBool` on a declaration other than `error`
- [ ] `E3314`: more than one of `EscapeToResult`, `EscapeToOption`, and `EscapeToBool` derived on the same `error`
- [ ] `E3315`: `EscapeToResult`, `EscapeToOption`, or `EscapeToBool` placed as a bound on an error set or effect set type parameter

## Compatibility

- `?` is currently unused in expressions, and `!` is only a prefix unary operator (`[grammar.expr]`). Not adding `?` or `!` to `[lex.continuation]` guarantees that a leading `!x` on a new line keeps its current meaning.
- Enabling `option-error-operators` adds `Result`, `Ok`, `Err`, `AbsentError`, `AssertionError`, `EscapeToResult`, `EscapeToOption`, and `EscapeToBool` to the Prelude. Existing code that defines any of those names shadows the Prelude entry and receives `W2102`.
- `Option.or_fail` (`[api.option]`) stays unchanged and coexists with `!`.
- Introducing `Result[A, E]` revises `[error.not]`.
- Because `!` targets built-in types and `?` uses built-in marker traits via `derive`, no associated types or higher-kinded types are introduced.
- The feature lands behind `--experimental-option-error-operators` (`[intro.experimental]`).

## Implementation

- Lexer and parser: add postfix `?` and `!` to `postfix` in `[grammar.expr]`.
- Type checker: check `!` against `Option`, `Result`, `Bool`, and `Never`; check `?` by counting concrete `EscapeTo*` tags in `E` and verifying `()` / `Never` for `EscapeToBool`; infer type parameters written as the second argument of `Result` as single error types and enforce single-error-type instantiation (`E3202`); enforce `derive` rules for `EscapeTo*` and count `?` uses for `W3301`.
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

## Prior art

- **Converting a throwing expression into an optional value** (Swift `try?`): converts a failing expression into `Optional` by catching every error into `nil`, whereas `?` here catches only a single opted-in concrete error tag and preserves unrelated errors.
- **Postfix `!` for unwrapping or asserting presence** (Swift `opt!` / `try!`, Kotlin `!!`, TypeScript `!`): crashes or throws an unchecked exception on failure, whereas `!` here raises a checked error in `fails`.
- **Function-level early return with postfix `?`** (Rust `?`): propagates failure upward out of the enclosing function via the `Try` trait, the opposite direction of `?` here.
- **Distinguishing absence and failure with `?` and `!` in types** (Zig `?T` and `!T`): uses `?` for optional values and `!` for error unions at the type level.
- **Trailing `!` for failing variants in naming conventions** (Elixir, Ruby): marks functions that raise on failure rather than returning a tagged value; this proposal avoids duplicate names by using postfix operators instead.

## Open questions

- **Names of the Prelude default error types**:
  - This proposal uses `AbsentError` and `AssertionError` (meaning-based). Because `Std.Dynamic.Presence` defines a constructor `Absent` (`[api.std.dynamic.presence]`) and `assert` raises a defect rather than an error (`[test.assert]`), whether to use the constructor-based pair `NoneError` and `FalseError` instead.
- **Names of the `!` and `?` operators in the specification and documentation**:
  - Candidates: `fail` / `escape` operator; `require` / `attempt` (or `require` / `escape`) operator; `unwrap` / `wrap` (or `reify`) operator; `match-fail` / `escape-wrap` operator.
- **Whether to expose `EscapeToOption` and `EscapeToBool` publicly**:
  - Instead of exposing all three marker traits in the Prelude, exposing only `EscapeToResult` for user `error` declarations while treating `AbsentError -> Option[A]` and `AssertionError -> Bool` as built-in rules would keep the Prelude smaller, remove `E3314`, and ensure user-defined errors never silently discard fields via `?` (callers wanting `Option` or `Bool` can write `expr?.ok()` or `expr?.is_ok()`).
- **Future extensions (out of scope for this proposal)**:
  - Extending `!` to user-defined types (requires associated types) and `?` to user-defined container types (requires higher-kinded types or generic associated types).
  - Supporting `f()?` inside generic functions with `[E: EscapeToResult]` bounds by carrying the error tag identity in the trait dictionary.
  - Constrained polymorphic error handlers (e.g., logging all remaining errors that satisfy `Show`), which relates to `[open.list]` #30 and run-time dispatch.

## Decision

