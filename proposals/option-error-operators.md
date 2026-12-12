---
title: Postfix ? and ! operators between values and fails
authors: [somnicattus]
status: implemented
issue:
touches: [glossary.terms, intro.experimental, kw.non-keyword, grammar.expr, fn.operator, error.fail, error.escape, error.fails, error.not, type.rules, trait.builtin, lib.prelude, lib.api-rules, api.prelude, api.option, api.bool, api.result (new), fn.loop, dyn.order, diag.list, fmt.space]
requires: []
related: [escape-wildcard-arm, method-call]
pr: 1034
decided: 2026-12-12
---

# Postfix `?` and `!` operators between values and fails

## Summary

Adds postfix `!`, the divert operator (converting `Option`, `Result`, and `Bool` values into `fails` via `match` and `fail`), and postfix `?`, the rejoin operator, in two forms that convert one error of an expression via `escape`: `expr?` converts `Option.Missing` into `Option` and `Bool.Unmet` into `Bool`, and `expr?T?` converts the error `T` named between the two `?` into `Result`. A minimal Prelude `Result[A, E]` type and the error types `Option.Missing` and `Bool.Unmet`, declared in the modules `Option` and `Bool` rather than in the Prelude, come with them. No new control-flow exit path, run-time change, marker trait, associated types, or higher-kinded types are introduced. The feature lands as the experimental feature `option-error-operators` (`[intro.experimental]`).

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
res = Int.parse(s)?ParseError?
results = strings.map(|s| Int.parse(s)?ParseError?) # List[Result[Int, ParseError]]
errors = results.filter_map(Result.err)

# Option -> fails
user = users.find(id)! # User fails Option.Missing

# Result -> fails (lossless round-trip back to the original error)
nums = results.map(|r| r!) # List[Int] fails ParseError

# Combine multiple Option values (! diverts each absence, ? rejoins them as one Option)
city = { users.find(id)!.profile!.address!.city }? # Option[String]
final_price = {
  item = items.find(item_id)!
  coupon = coupons.find(coupon_id)!
  item.price - coupon.discount
}? # Option[Int]

# Bool <-> () fails Bool.Unmet
# check: fn(Input) -> () fails Bool.Unmet
inputs.each(|x| is_valid(x)!) # () fails Bool.Unmet
valid_inputs = inputs.filter(|x| check(x)?)

# Contextual error conversion uses existing escape
user = users.find(id)! escape { Option.Missing -> fail NotFound(id:) }
```

### 3. Preventing accidental swallowing of unrelated errors

An operator that unconditionally turns every error into a value would silently swallow failures that should propagate (such as `DbError`). `expr?` catches only `Option.Missing` and `Bool.Unmet`, the errors that postfix `!` raises, and only when exactly one of them is present; `expr?T?` catches only the error `T` that it names. Unrelated errors keep propagating:

```emel
# find_user: fn(Int) -> Option[User] fails DbError
# ? converts Option.Missing; DbError propagates
user_name = {
  user = find_user(id)! # fails DbError | Option.Missing
  user.name
}? # Option[String] fails DbError

# Std.Json.decode fails SyntaxError | DecodeError
# ?SyntaxError? converts SyntaxError; DecodeError propagates
parsed = Json.decode(text)?SyntaxError? # Result[A, SyntaxError] fails DecodeError, for the decoded type A
```

`?` tells errors apart only by their tags, and every postfix `!` raises the same `Option.Missing` or `Bool.Unmet`. So these two errors are kept out of the `fails` of public declarations (W3203), and the `!` and the `?` that pass them meet inside one module.

## Proposal

### Syntax

Add postfix `?`, `?T?`, and `!` to `postfix` in `[grammar.expr]` (Rank 1 in `[fn.operator]`):

```ebnf
postfix = primary { "(" [ args ] ")" | "." lower_name | "." type_name "(" [ args ] ")" | "?" [ type_ref "?" ] | "!" }
```

- In `?T?`, `T` is the name of an error type, written as in a fails clause (`?ParseError?`, `?Json.SyntaxError?`). Only the name is written: no fields, pattern, or guard. A name of another kind, including a type parameter, is E2106.
- A type name after postfix `?` always starts `?T?`: an expression followed by a type name forms no other expression.
- Because `block` is a `primary`, `{ ... }?`, `{ ... }?T?`, and `{ ... }!` parse without additional grammar rules.
- Unary `!x` (Rank 2), comparison operators (Rank 5), and pipe `|>` (Rank 8) bind more loosely than `postfix` (Rank 1). Therefore `!flag_opt!` parses as `!(flag_opt!)`, `count > 0!` parses as `count > (0!)`, and `s |> Int.parse?ParseError?` parses as `s |> (Int.parse?ParseError?)`. To apply `!` to a negated or compared `Bool`, or `?` to a pipe expression, enclose the operand in parentheses: `(!is_empty)!`, `(count > 0)!`, `(s |> Int.parse)?ParseError?`. Conversely, `users.find(id)! |> format_user` parses as `(users.find(id)!) |> format_user`.
- `x == opt!` parses as `x == (opt!)`, not `(x == opt)!`. Both operands of a comparison have the same type, so for `opt: Option[A]` the first reading needs `x: A` and the second `x: Option[A]`: unless an operand has type `Never` (and its evaluation does not complete), at most one of them is well typed, so a comparison that compiles has only one possible reading. The same holds for `Result` and `Bool`, and for `?`: `x == e?T?` needs `x` to have the type that `?T?` produces (`Result[A, T]`), and `(x == e)?T?` needs `x: A`. When the written form is a type mismatch (`x == opt!` with `x: Option[Int]`), the help of E3001 suggests `(x == opt)!`.
- No space is placed before postfix `?` or `!`, or inside `?T?` (`[fmt.space]`).
- A line break MUST NOT precede postfix `?` or `!`, or the name or the closing `?` of `?T?`: `?` and `!` are not added to the continuation tokens of `[lex.continuation]`. A `!` at the start of a line always starts a new statement with unary logical negation.

### Meaning

`!` (divert, value to `fails`) and `?` (rejoin, expression `fails` to value) form a symmetric pair (`x!? == x` for `Option` and `Bool`, and `x!?F? == x` for `Result[A, F]` when `F` is a concrete error type, not a type parameter) over the three built-in two-branch sum types covering whether the success and failure branches carry data (`1 + E` is covered by `Result[(), E]`):

| | Failure carries data (`E`) | Failure carries no data (`()`) |
|---|---|---|
| **Success carries data (`A`)** | `Result[A, E]` | `Option[A]` |
| **Success carries no data (`()`)** | `Result[(), E]` | `Bool` |

The names say where the absence of a value (`None`, `False` or `Err(e)`) ends. A value of one of these types holds its absence as data, on the path of normal completion. `!` diverts the absence out of that path into `fails`, where it becomes a branch of control flow, and `?` rejoins such a branch, an error in `fails`, to normal completion as data, whether postfix `!` or a failing call raised it. Neither changes what it moves: `Option.Missing` and `Bool.Unmet` have no fields, so they carry in `fails` exactly what `None` and `False` carry as values (nothing), and `Err(e)` and the raised `e` carry the same `e`. This is why `x!?` and `x!?F?` give back `x`.

#### `!` (divert: value to `fails`)

In this proposal, `!` applies to the built-in types `Option[A]`, `Result[A, E]`, and `Bool` (generalizing to user-defined types requires associated types and is left for future work).

Two fieldless error types are added, each to the module of the type whose absence it carries (`[api.option]`, `[api.bool]`), and not to the Prelude:

```emel
# core/option.emel
pub error Missing derive Eq, Show

# core/bool.emel
pub error Unmet derive Eq, Show
```

They are written qualified, as `Option.Missing` and `Bool.Unmet`, like the functions of those modules:

- The name says which type's absence the error came from. This matches what the operators do: neither changes what it moves, and the error stands in `fails` for the `None` or `False` that `!` diverted.
- The only names added to the Prelude are `Result`, `Ok` and `Err`, so a program's own error named `Missing` or `Unmet` shadows no Prelude name and receives no W2102.
- The names take no meaning that the language already gives to another name, unlike `AbsentError` and `AssertionError` (Alternative 14): `Absent` is a constructor of `Std.Dynamic.Presence` (`[api.std.dynamic.presence]`), and `assert` raises a defect rather than an error (`[test.assert]`).
- They name the situation, without an `Error` suffix, as the fieldless errors of the standard library do (`NoPermits`, `QueueClosed`).
- The qualified names are longer, but they are written almost only in `escape` arms and `fails` clauses. Code that only converts writes `!` and `?`, which name neither error.

For an expression `expr` of type `Option[A]`, `Result[A, E]`, or `Bool`, `expr!` evaluates `expr` and either produces the inner value or fails with the corresponding error:

```emel
# Option[A] -> A fails Option.Missing
expr match {
  Some(v) -> v
  None    -> fail Option.Missing
}

# Result[A, E] -> A fails E
expr match {
  Ok(v)  -> v
  Err(e) -> fail e
}

# Bool -> () fails Bool.Unmet
expr match {
  True  -> ()
  False -> fail Bool.Unmet
}
```

On `Never`, `expr!` evaluates to `Never` without adding any error to `E`.

`expr!` evaluates `expr` and then matches on its value (`[dyn.order]`). So the operand of `!` is not a tail position (`[fn.loop]`): in a loop expression `loop go(..) { .. }`, `go(..)!` is E3111, as `go(..) + 1` is.

#### `?` (rejoin: expression `fails` to value)

`?` has two forms. `expr?T?` converts the error `T` that it names into `Result`. `expr?` converts `Option.Missing` or `Bool.Unmet`, the errors that postfix `!` raises, into `Option` or `Bool`. Each form evaluates `expr` as the target of an `escape` expression (`[error.escape]`) that catches only that one error: all other tags in the error set `E` of `expr` propagate unchanged, defects and interruptions are not caught, and nothing is removed from opaque error set variables.

- `expr?T?` evaluates to `Ok(v)` on normal completion, or `Err(e)` where `e` is the raised `T` value. For `ParseError(input: String)`, `expr?ParseError?` is equivalent to `Ok(expr) escape { ParseError(input:) -> Err(ParseError(input:)) }`.
- `expr?` catches `Option.Missing` or `Bool.Unmet` when exactly one of them is a concrete tag in `E`:
  - `Option.Missing`: evaluates to `Some(v)` on normal completion, or `None` when `Option.Missing` is raised (`Some(expr) escape { Option.Missing -> None }`).
  - `Bool.Unmet` (when `expr` has type `()` or `Never`): evaluates to `True` on normal completion, or `False` when `Bool.Unmet` is raised:
    ```emel
    {
      expr
      True
    } escape {
      Bool.Unmet -> False
    }
    ```

Any error type can be named in `?T?`. Naming it at the use site is what opts the error in, so no declaration needs to, and `Result` keeps every field of the error. Only `Option.Missing` and `Bool.Unmet`, which have no fields, become `None` and `False`, so `?` never discards the fields of an error.

`expr?` and `expr?T?` are evaluated as the escape around `expr` shown above (`[dyn.order]`). So the operand of `?` is not a tail position (`[fn.loop]`): `go(..)?` and `go(..)?T?` in a loop expression are E3111, as a call inside the target of an `escape` is, and the linter treats a call there as a call inside the target of an escape.

#### Keeping `Option.Missing` and `Bool.Unmet` inside a module

Every postfix `!` raises the same tag, so `?` cannot tell an `Option.Missing` that a `!` in its operand raised from one that a called function let through:

```emel
# A library lets the Option.Missing of its ! through a public function (W3203)
pub fn primary_email(user: User) -> String fails Option.Missing {
  user.emails.head()!.address
}

# The caller
label = {
  user = users.find(id)!
  email = primary_email(user) # its Option.Missing also becomes None
  "#{user.name} <#{email}>"
}? # Option[String]: None for no user and for no email alike
```

W3203 is reported when the E of a public declaration has `Option.Missing` or `Bool.Unmet` as a concrete tag (`[error.fails]`):

- the E of a `pub fn`: its fails clause, or the E inferred when the clause is omitted (`[module.pub-signature]`);
- the `fails` of a function of a `pub` trait (`[trait.effects]`);
- the `fails` of an operation or a handler member of a `pub` effect (`[effect.decl]`).

The warning points at the tag in the fails clause, or at the name of a `pub fn` whose fails clause is omitted. Its help asks for the absence to be decided at the public boundary: return `Option` or `Bool`, or turn it into a named error with `escape` (`users.find(id)! escape { Option.Missing -> fail NotFound(id:) }`). The two errors then stay within the range where `!` and `?` pass them back and forth inside a module.

Only the E of the declaration itself is checked, not the fails of the function types in its parameters or return type. A function type in a parameter belongs to a function that the caller supplies, whose own `!` may raise these errors for the callee to rejoin (`fn attempt[A](f: fn() -> A fails Option.Missing) -> Option[A] { f()? }`). An error set type parameter is not a concrete tag, so a function that passes the errors of its argument through (`fails E`) is not warned about. The standard library keeps both errors out of its public API (`[lib.api-rules]`).

#### `Result[A, E]` (`core/result.emel`, `[api.result]`)

`enum Result[A, E] { Ok(A), Err(E) }` and its constructors `Ok` and `Err` are added to the Prelude (`[lib.prelude]`, `[kw.non-keyword]`, `[api.prelude]`).

- The second type argument `E` MUST be a single error type (instantiating it with a non-error type is E3202, `[error.fail]`). Writing a type parameter as the second type argument of `Result` (`Result[A, E]`) infers that type parameter as a single error type, even when it does not appear in a `fails` clause. This prevents non-`error` failure representations such as `Result[Int, String]` and keeps `Result` strictly paired with `fails`.
- Standard library APIs continue to use `fails` rather than returning `Result` (`[lib.api-rules]`). `Result` exists for holding and collecting failures locally via `?T?`.
- The `Result` module provides only the minimal conversion, extraction, and predicate functions (it intentionally omits `map`, `and_then`, and `map_err`):
  - `ok[A, E](r: Result[A, E]) -> Option[A]`
  - `err[A, E](r: Result[A, E]) -> Option[E]`
  - `or[A, E](r: Result[A, E], default: A) -> A`
  - `is_ok[A, E](r: Result[A, E]) -> Bool`
  - `is_err[A, E](r: Result[A, E]) -> Bool`
- `Result` implements `Eq`, `Ord`, and `Show` when both `A` and `E` do (`impl Result[A: Eq, E: Eq]: Eq`, `impl Result[A: Ord, E: Ord]: Ord`, `impl Result[A: Show, E: Show]: Show`). `Ord` orders `Ok(_) < Err(_)` (declaration order, comparing contents for the same variant), and `Show` writes `Ok(1)` and `Err(ParseError(input: "a"))`.

### Typing rules

1. **`expr!`**:
   - If `expr : Option[A] fails E uses R`, then `expr! : A fails E | Option.Missing uses R`.
   - If `expr : Result[A, F] fails E uses R`, then `expr! : A fails E | F uses R`.
   - If `expr : Bool fails E uses R`, then `expr! : () fails E | Bool.Unmet uses R`.
   - If `expr : Never fails E uses R`, then `expr! : Never fails E uses R` (nothing is added to `E`).
   - Any other type is a compile error (`E3204`). If the type of `expr` is still an undetermined type variable after inference of the enclosing definition finishes, it is also `E3204`.

2. **`expr?T?`**:
   - Let `expr : A fails E uses R`. `T` MUST name an error type (`E2106` for a name of another kind, including a type parameter).
   - `expr?T? : Result[A, T] fails E' uses R`, where `E'` is `E` with the tag `T` removed. As for an escape arm (`[error.escape]`), nothing is removed from opaque error set variables.
   - If `E` contains no opaque set variable and does not contain `T`, the result is always `Ok`, and `W3201` is reported, as for an escape arm that handles an error the expression cannot raise.

3. **`expr?`**:
   - Let `expr : A fails E uses R`.
   - Let `S` be the set of `Option.Missing` and `Bool.Unmet` that appear in `E` as concrete tags. Opaque error set variables and single-error type parameters are not included in `S`.
   - If `|S| == 1` (`S = {T}`), `T` is removed from `E` and the result type is:
     - `Option[A]` when `T` is `Option.Missing`;
     - `Bool` when `T` is `Bool.Unmet`, requiring `A` to be `()` or `Never` (`E3207` otherwise).
   - If `|S| == 0` (including when `E` contains only opaque set variables), it is a compile error (`E3205`). When `E` contains concrete tags, the help suggests `?T?` naming one of them (`Int.parse(s)?ParseError?`).
   - If `|S| == 2`, it is a compile error (`E3206`), advising the use of `escape`.

## Diagnostics

- [x] `E3001` (existing): when prefix `!` receives `()` produced by a postfix `!` (as in `!(flag!)`), add a help suggesting `(!flag)!`; when the right operand of a comparison is a postfix `!` or `?` expression and the comparison is a type mismatch (as in `x == opt!` with `x: Option[Int]`), add a help suggesting `(x == opt)!`
- [x] `E2106` (existing): also reported when the name in `?T?` is not an error type, including a type parameter
- [x] `E3202` (existing): also reported when the second type argument of `Result` is not a single error type
- [x] `E3204`: operand of `!` is not `Option`, `Result`, `Bool`, or `Never` (with a help suggestion to add parentheses when `!` appears on the right-hand side of a comparison such as `count > 0!`)
- [x] `E3205`: operand of `?` has neither `Option.Missing` nor `Bool.Unmet` as a concrete tag in its error set (with a help suggesting `?T?` when the error set has concrete tags)
- [x] `E3206`: operand of `?` has both `Option.Missing` and `Bool.Unmet` (ambiguous; suggests `escape`)
- [x] `E3207`: operand of `?` whose matched error is `Bool.Unmet` does not have type `()` or `Never`
- [x] `W3201` (existing): also reported for `?T?` when the operand never raises `T`
- [x] `W3203`: the E of a `pub fn`, or the `fails` of a function of a `pub` trait or of an operation or handler member of a `pub` effect, has `Option.Missing` or `Bool.Unmet` as a concrete tag (`W3202` is taken by `named-error-sets`, #1077)
- [x] `E3111` (existing): a call to the name of a loop expression in the operand of postfix `!` or `?`, with a label that names the operator

## Compatibility

- `?` is currently unused in expressions, and `!` is only a prefix unary operator (`[grammar.expr]`). Not adding `?` or `!` to `[lex.continuation]` guarantees that a leading `!x` on a new line keeps its current meaning.
- Enabling `option-error-operators` adds `Result`, `Ok`, and `Err` to the Prelude. Existing code that defines any of those names shadows the Prelude entry and receives `W2102`. `Missing` and `Unmet` are added to the modules `Option` and `Bool`, not to the Prelude, so a program's own definitions of those names keep their meaning and receive no warning.
- `Option.or_fail` (`[api.option]`) stays unchanged and coexists with `!`.
- Introducing `Result[A, E]` revises `[error.not]`.
- Because `!` targets built-in types, `expr?` converts the two errors of `Option` and `Bool` by a built-in rule, and `?T?` names the error it converts, no marker trait, associated types, or higher-kinded types are introduced.
- The feature lands behind `--experimental-option-error-operators` (`[intro.experimental]`).
- Open proposals that use `?`:
  - `option-type-suffix` (#989) writes `T?` for `Option[T]` in type positions. It does not conflict lexically, because that `?` follows a type and this one follows an expression, but it keeps the sentence "there is no `?` operator" in `[error.not]` and adds one to its new section; whichever of the two lands later revises those sentences. Under both proposals, `T?` always means `Option[T]`, while `expr?` has type `Option` or `Bool` depending on the matched error, and `expr?T?` has type `Result`.
  - `predicate-function-names` (#619) allows `?` at the end of a function name. It conflicts lexically with this proposal on `foo?`, which this proposal reads as the name `foo` followed by postfix `?` (`[lex.name]` stays unchanged).
- Out of scope of this proposal, left to later proposals:
  - Extending `!` to user-defined types (requires associated types) and `?` to user-defined container types (requires higher-kinded types or generic associated types).
  - Supporting `?F?` for a single-error type parameter `F` inside generic functions, by carrying the identity of the error tag at run time.
  - A pattern between the two `?` of `?T?` (Alternative 11).
  - Extending W3203 to the fails of the function types inside a public signature or a `pub` type, such as a returned function (`pub fn finder() -> fn(Int) -> User fails Option.Missing`). A warning added later breaks no program.
  - Constrained polymorphic error handlers (e.g., logging all remaining errors that satisfy `Show`), which need trait bounds on error set type parameters and run-time dispatch (`[open.list]` #30 asks the corresponding question for effect set type parameters).

## Implementation

- Lexer and parser: add postfix `?`, `?T?`, and `!` to `postfix` in `[grammar.expr]`.
- Type checker: check `!` against `Option`, `Result`, `Bool`, and `Never`; treat the operands of `!` and `?` as positions that are not tail positions for E3111; resolve the name in `?T?` to an error type (E2106) and report W3201 when the operand never raises it; check `?` by counting `Option.Missing` and `Bool.Unmet` among the concrete tags in `E` and verifying `()` / `Never` for `Bool.Unmet`; infer type parameters written as the second argument of `Result` as single error types and enforce single-error-type instantiation (`E3202`); after inference, look for `Option.Missing` and `Bool.Unmet` among the concrete tags in the E of public declarations (W3203).
- Lowering: desugar `expr!` to `match` + `fail`, and `expr?` and `expr?T?` to `escape`. No target-specific run-time changes are required for JS, native, or WASM.

## Alternatives

1. **Lifting function values (`f!` / `f?`, enabling point-free `strings.map(Int.parse?ParseError?)`)**:
   - Rejected because lifting function values introduces five separate complications: named arguments (`[fn.args]` gives function values no parameter names), method calls (`s.parse?()`), unresolvable ambiguity on higher-order failing expressions (`get_parser(fmt)?T?` where both the call and the returned function fail, which parentheses cannot disambiguate), evaluation timing of the function expression before closure creation, and polymorphism when lifting generic functions (`List.get!`).
   - Restricting `!` to values and `?` to expressions avoids all five, while `strings.map(|s| Int.parse(s)?ParseError?)` remains concise.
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
7. **Adding source-location fields to `Option.Missing` / `Bool.Unmet`**:
   - Rejected because tracking failure locations is a general concern for all errors, not specific to `Option` or `Bool`, and fieldless tags keep `escape { Option.Missing -> ... }` concise.
8. **Converting other errors into `Option` or `Bool` with `?`**:
   - A form such as `?T?` into `Option`, or marker traits `EscapeToOption` and `EscapeToBool` that an error derives, would let any other error convert to `Option` or `Bool`, as `Option.Missing` and `Bool.Unmet` do by the built-in rule.
   - Rejected because a function whose failure is meant to become `None` or `False` can return `Option` or `Bool` instead of failing; raising an error only for `?` to turn it back into a value adds a step and discards the error's fields. The remaining use, leaving a block early, also needs to carry a value of the success type, which is a separate mechanism for a separate proposal.
   - Without them, `Option.Missing` is the only tag that converts to `Option`, and `Bool.Unmet` the only one that converts to `Bool`, so whether `?` should catch several tags that convert to the same type does not arise.
9. **Other names for the operators**:
   - `fail` / `escape` operator: these are already the names of the constructs that the operators expand to, so a sentence about the expansion becomes ambiguous ("the `fail` operator expands to a `fail`").
   - `unwrap` / `wrap` operator: suggests that `!` always produces a value, while it may fail.
   - `require` / `attempt` operator: names the intent at the use site (`!` requires the value to be present, and `?` attempts the expression). It does not extend to operators that give their own replacement for the absence, such as a fallback value or a given error (#1052): a "binary require" says nothing about what replaces the absence. `divert` / `rejoin` name the path where the absence ends, which a given replacement does not change.
   - `reflect` / `reify` operator: names the conversion between control flow and data that `!` and `?` perform, but does not say which way the absence goes to a reader without that background.
   - `match-fail` / `escape-wrap` operator: names the expansion rather than what the operator does to the absence.
   - `merge` for `?`: `[glossary.terms]` already uses merge for `L by E`.
10. **A built-in marker trait `EscapeToResult` that an error derives, with `expr?` converting it into `Result`** (an earlier version of this proposal):
    - `?` would find the one error in `E` that derives it by itself, so `Int.parse(s)?` would be `Result[Int, ParseError]`.
    - Rejected because whether a failure should become a value is decided where it is caught, not where the error is declared. The declaring library cannot know it, and an API that raises two derived errors makes `?` ambiguous: `Std.Json.decode` raises `SyntaxError | DecodeError`, so neither could derive it, while `Json.decode(text)?SyntaxError?` names the one to convert. The trait also needs rules of its own: derivable on `error` declarations only, no `impl`, no bound on error set or effect set type parameters, and counting a `?` as a requirement for W3301. `Result` keeps the error's fields, so letting any error convert loses nothing, and the name at the use site tells the reader which error becomes `Err`.
11. **A pattern between the two `?` (`?HttpError(status: 404)?`, with a guard)**:
    - Rejected because a pattern that does not accept every value of the error leaves the tag in `E` (`[error.escape]`), and a guard can itself contain a postfix `?`, so the closing `?` would need a rule to be found. `escape` already handles some values of an error. Only a name is written, so a later version can allow a pattern there without changing what a program means.
12. **`?T` without the closing `?`**:
    - The name alone is enough for the grammar, but without the closing `?`, `x?ParseError.is_ok()` reads as if `.is_ok` belonged to `ParseError`, and `x?ParseError(input:)` would be a call of the `Result`, reported as a type error instead of a note that only a name is written. The closing `?` marks where the name ends.
13. **One error for both `None` and `False`**:
    - `Bool` has the shape of `Option[()]`, so `!` could raise one error on both `None` and `False`, and `?` could produce `Bool` for an operand of type `()` and `Option[A]` otherwise. A block could then mix both, as in `{ u = find(id)!; u.active!; u.name }?`, which is E3206 here.
    - Rejected because the type of the result would depend on whether the operand has type `()`: `x!?` would not give back an `x: Option[()]`, an operand of type `Never` would need its own rule, and the type of the operand would have to be known before `?` is checked.
    - Named error sets (#1077) would not change this: the two errors stay apart because the result of `?` (`Option` or `Bool`) depends on which one it catches.
14. **Other names for the errors that postfix `!` raises**:
    - `AbsentError` and `AssertionError` in the Prelude (an earlier version of this proposal): named by what went wrong, so `fails AbsentError` reads as a description of the failure. Rejected because names in the Prelude are shadowed by a program's own errors of the same names (W2102), `AbsentError` overlaps the constructor `Absent` of `Std.Dynamic.Presence` (`[api.std.dynamic.presence]`), and `AssertionError` is easily taken for the failure of `assert`, which raises a defect rather than an error (`[test.assert]`).
    - `NoneError` and `FalseError` in the Prelude: named by the constructor that `!` diverts. Needing no qualification is their only advantage over `Option.Missing` and `Bool.Unmet`, and they share the other drawbacks of names in the Prelude.
    - `Option.NoValue` for `Option.Missing`, and `Bool.Unsatisfied` or `Bool.Refuted` for `Bool.Unmet`. `Option.Empty` was not taken, because empty reads as a collection without elements.
15. **Choosing what `?` catches by the type of the value of its operand**:
    - In one form, `?` catches only `Bool.Unmet` when the operand has type `()`, and only `Option.Missing` otherwise, leaving the other to propagate. In the other, `?` catches both, and the type of the value decides the result: `Bool` for `()`, and `Option[A]` otherwise. Either form removes E3206 and E3207, so there are fewer rules.
    - Rejected because both errors are meant to be rejoined by a nearby `?` and not to spread through `fails`, so a mix of them is more likely a mistake than an intent. In the first form, the error that is not caught leaves the `?` and is reported only where a fails clause does not declare it (E3201), and `{ u = find(id)!; send_mail(u.email) }?` is E3205 because the block ends in `()`. In the second form, an absent value and an unmet condition silently become the same `None` or `False`. E3206 reports the mix at the `?`, where `escape` can say what each of them means.
    - Both forms also make the result depend on whether the value has type `()`, so `x!?` would not give back an `x: Option[()]`, and the type of the operand would have to be known before `?` is checked (Alternative 13).

## Prior art

- **Converting a throwing expression into an optional value** (Swift `try?`): converts a failing expression into `Optional` by catching every error into `nil`, whereas `?` here catches only `Option.Missing` or `Bool.Unmet`, and `?T?` only the error it names, preserving unrelated errors.
- **Postfix `!` for unwrapping or asserting presence** (Swift `opt!` / `try!`, Kotlin `!!`, TypeScript `!`): crashes or throws an unchecked exception on failure, whereas `!` here raises a checked error in `fails`.
- **Function-level early return with postfix `?`** (Rust `?`): propagates failure upward out of the enclosing function via the `Try` trait, the opposite direction of `?` here.
- **Distinguishing absence and failure with `?` and `!` in types** (Zig `?T` and `!T`): uses `?` for optional values and `!` for error unions at the type level.
- **Trailing `!` for failing variants in naming conventions** (Elixir, Ruby): marks functions that raise on failure rather than returning a tagged value; this proposal avoids duplicate names by using postfix operators instead.

## Open questions

## Decision

Code that needed the other representation of a failure had to write it by hand: a local enum and an escape arm per error to hold a failure as a value, and nested `Option.and_then` to combine several Option values, because the standard library gives each operation one form (`fails` for an error, Option for absence). Postfix `!` diverts the absence held by an Option, a Result or a Bool into `fails`, and postfix `?` rejoins one error to normal completion as a value: `expr?` catches `Option.Missing` or `Bool.Unmet`, the errors that `!` raises, and `expr?T?` catches the error `T` it names into `Result[A, T]`. Both are defined by `match`, `fail` and `escape`, so they add no control-flow path, and every other tag keeps propagating. A marker trait that an error derives to opt into `Result` was rejected, because whether a failure becomes a value is decided where it is caught, not where the error is declared, and an API raising two such errors made `?` ambiguous. Errors in the Prelude (`AbsentError` and `AssertionError`, or `NoneError` and `FalseError`) were rejected for `Option.Missing` and `Bool.Unmet` in the modules of their types: they shadow no program's names, overlap neither `Std.Dynamic.Presence.Absent` nor the defect of `assert`, and say which type's absence they carry. Because `?` tells errors apart only by their tags, W3203 keeps these two errors out of the `fails` of public declarations, so the `!` and the `?` that pass them meet inside one module. `?F?` for a type parameter, `!` and `?` on user-defined types, and `?F?` for a named error set are left to later proposals.
