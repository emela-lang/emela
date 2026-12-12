---
title: Coalescing operator ?? for a fallback value or a given error
authors: [somnicattus]
status: draft
issue:
touches: [glossary.terms, intro.experimental, grammar.expr, fn.operator, fn.loop, error.escape, error.not, type.rules, diag.list, dyn.order, fmt.wrap]
requires: [option-error-operators]
related: []
---

# Coalescing operator `??` for a fallback value or a given error

## Summary

Adds the coalescing operator `??` on values to the experimental feature `option-error-operators` (`[intro.experimental]`). `x ?? d` gives the fallback value `d` when `x` is `None` or `Err(_)`, and `x ?? fail e` fails with the error `e` there instead: the right operand of `??` may start with `fail` without parentheses. Both are shorthands for `match` that evaluate their right operand only when it is used. With postfix `?` and `?T?`, which turn the error of an expression into a value, they also apply to an expression that fails: `expr? ?? d`, `expr?T? ?? d`, and `expr? ?? fail e`. On a `Bool`, `||` already gives a fallback (`flag || d`) and `if` a given error (`if !flag { fail e }`), so `??` does not take a `Bool`.

## Motivation

### 1. Giving a domain error for an absent value

Postfix `!` raises `Option.Missing` on `None`. It has no fields: it says only that a value was absent. Code that reports the failure to its caller usually gives a domain error instead, which takes an `escape` after `!` today:

```emel
user = users.find(id)! escape { Option.Missing -> fail NotFound(id:) }
```

The `escape` names the error that it replaces, which is always the one that the `!` just before it raises. `x ?? fail e` fails with `e` directly, in place of `!` and its `escape`:

```emel
user = users.find(id) ?? fail NotFound(id:)
```

A public boundary is where a domain error is needed most: W3203 warns when the E of a public declaration has `Option.Missing` or `Bool.Unmet` (`[error.fails]`), because the `?` of a caller cannot tell which `!` raised it. This proposal adds `?? fail e` to the help of W3203.

On a `Bool`, `if` already does this: `if !is_positive(val) { fail OutOfRange(number: val) }` fails with `OutOfRange` when `is_positive(val)` is `False`.

### 2. One error for a group of lookups

Postfix `?` turns the `Option.Missing` of an expression back into `None` (`[error.escape]`), so `?? fail e` also applies to a block of several lookups that fail together:

```emel
order = {
  user = users.find(user_id)!
  item = items.find(item_id)!
  Order(user:, item:)
}? ?? fail NotFound(id: order_id)
```

As with any `?`, every `Option.Missing` that the block raises becomes `None`, not only the one of the last `!`, and the block must not also raise `Bool.Unmet` (E3206). To give each lookup its own error, apply `?? fail e` to each lookup:

```emel
user = users.find(user_id) ?? fail UserNotFound(id: user_id)
item = items.find(item_id) ?? fail ItemNotFound(id: item_id)
```

### 3. A fallback value that is computed only when needed

`Option.or(opt, default)` (`[api.option]`) and `Result.or(r, default)` (`[api.result]`) are ordinary functions, so `default` is evaluated before the call, even when it is not used. A fallback that calls a function with errors or effects is written with `match` today:

```emel
port = env.get("PORT") match {
  Some(p) -> p
  None    -> read_default_port()
}
```

`env.get("PORT") ?? read_default_port()` evaluates `read_default_port()` only when the variable is not set, and the errors and effects of `read_default_port()` become those of the expression directly, with no function value in between.

### What the current specification already allows

- `Option.or_fail(opt, err)` (`[api.option]`) gives the same result as `opt ?? fail err`, except that `err` is evaluated first. Constructing an error is usually cheap, so for one `Option` value `?? fail` is a notation. What it adds is `Result`, an expression that fails through `expr? ?? fail e`, and a form that sits in the same expressions as postfix `!` and `?` without a pipe.
- On a `Bool`, `if !flag { fail e }` already fails with `e` when `flag` is `False` (`[fn.if]`), and this proposal suggests that form. `flag || (fail e)` fails in the same case: `fail e` has type `Never`, which `||` takes as its right operand. The parentheses are needed because `fail` starts an `expr`, not an `and_expr` (Open questions).
- `Option.or` and `Result.or` give the same result as `??` when the fallback is a value that is already computed. They stay unchanged next to the operator: as ordinary functions they can be passed as function values without writing an anonymous function.

### The reasons `option-error-operators` gives against `expr!(Err)`

`option-error-operators` rejects the form `expr!(Err)` (its Alternatives 2) because `opt!(1)` on `Option[fn(Int) -> Int]` is ambiguous with a call, and because it duplicates `escape`.

- `??` is a binary operator, so `opt ?? fail E` cannot be read as a call of the unwrapped value.
- `x ?? fail e` is a shorthand for one form of `match`, as postfix `!` is: it fails with a given error where `!` fails with a fixed one, and it does not see the error of an `Err(_)` that it replaces. When the new error needs the error it replaces, `escape` is still written, and names the constructor that it replaces.

## Proposal

The operator acts on a value. Together with postfix `!` and `?` of `option-error-operators`, the conversions are named on two axes: the path of control flow where the absence of a value ends, and whether the absence is moved unchanged or replaced with the right operand of `??`:

| | Moved unchanged (postfix) | Replaced with the right operand of `??` |
|---|---|---|
| **Rejoin**: the absence ends on normal completion, as a value | `expr?`: `Option.Missing` to `None`, `Bool.Unmet` to `False`; `expr?T?`: a raised `e` to `Err(e)` | `x ?? d`: `None` and `Err(_)` to `d` |
| **Divert**: the absence ends in `fails` | `x!`: `None` to `Option.Missing`, `False` to `Bool.Unmet`, `Err(e)` to `e` | `x ?? fail e`: `None` and `Err(_)` to `e` |

- `??` is the coalescing operator. Its right operand says where the absence ends: a value rejoins it to normal completion, and `fail e` diverts it into `fails`.
- `Option.Missing` and `Bool.Unmet` have no fields, so they carry in `fails` what `None` and `False` carry as values: nothing. The postfix operators therefore lose nothing. `??` replaces an absence that carries nothing, except an `Err(_)`, whose error it discards, as `Result.or` does.
- On a `Bool`, `flag || d` gives `d` on `False`, and `if !flag { fail e }` fails with `e`, so `??` does not take a `Bool` (Alternative 6).

With postfix `?` and `?T?`, which rejoin one error in the `fails` of an expression as a value (`Option.Missing` as `None`, `Bool.Unmet` as `False`, the named `T` as `Err(_)`), `??` writes each of the four combinations of where the absence is and what replaces it:

| Where the absence is | Replaced by a value | Replaced by an error |
|---|---|---|
| A value: `None`, `Err(_)` | `x ?? d` | `x ?? fail e` |
| An error in the `fails` of an expression | `expr? ?? d`, `expr?T? ?? d` | `expr? ?? fail e`, `expr?T? ?? fail e` |

- `Err(_)` in the row "A value" is usually a failure that `?T?` turned into a `Result`: standard library APIs fail rather than return `Result` (`[lib.api-rules]`). So `Int.parse(s)?ParseError? ?? 0` gives `0`, and `Int.parse(s)?ParseError? ?? fail Invalid(input: s)` fails with `Invalid`, in place of a `ParseError`. The name in `?T?` says which error is discarded.
- The cases that a cell leaves out are written otherwise: `||` to give a value on `False` and `if` to give an error, `escape` for an error that the new error needs to look at, and `escape` for an expression whose `fails` has both `Option.Missing` and `Bool.Unmet`.

```emel
user = users.find(id) ?? fail NotFound(id:)
port = env.get("PORT") ?? "8080"
count = Int.parse(s)?ParseError? ?? 0
```

### Composing with postfix `!` and `?`

Postfix `!` diverts an absence into `fails`, and postfix `?` around an expression rejoins it as a value. A sequence of steps that may each be absent therefore needs no operator of its own: a pipe, a method call or field access, and the statements of a block all stop at the first `!` that fails, and the `?` around them gives one `None` for all of them. `??` then gives the value or the error for the whole sequence:

```emel
city = (find_user(id)!.address!.city)? ?? "unknown"
name = (find_user(id)! |> display_name)? ?? "guest"
email = (find_user(id)! |> primary_email)!? ?? fail NoEmail(id:)
```

- In the first line, the field `address` has type `Option[Address]`, and the `?` covers both `!`.
- In the second, `display_name` returns a `String`, so the parenthesized expression with `?` has type `Option[String]`.
- In the third, `primary_email` returns an `Option[String]`: the `!` after the parentheses takes out its contents, and the `?` turns either absence into one `None`. Without the parentheses and the `?`, `find_user(id)! |> primary_email ?? fail NoEmail(id:)` replaces only the absence of the email, and the `Option.Missing` of `find_user(id)!` stays in `fails`.
- As with any `?`, the expression inside must not raise both `Option.Missing` and `Bool.Unmet` (E3206).

### Syntax

Add `??` to `pipe_expr` in `[grammar.expr]`, at the rank of `|>`, with a right operand that may start with `fail`:

```ebnf
pipe_expr = or_expr { "|>" or_expr | "??" [ "fail" ] or_expr }
```

- Without `option-error-operators`, `pipe_expr` has only `|>`.
- `??` has the rank of `|>` in `[fn.operator]`, and associates to the left together with it, so a pipeline is read from left to right: `x |> f ?? d |> g` is `((x |> f) ?? d) |> g`.
- A chain of fallbacks also groups to the left: `a ?? b ?? c` is `(a ?? b) ?? c`, where `a ?? b` has type `Option[A]` when `a` and `b` both have it (Typing rules), and `a ?? b ?? fail E` is `(a ?? b) ?? fail E`. Both give the contents of the first of `a` and `b` that is present, and evaluate `a`, `b` and the last operand in that order, only as far as needed.
- Consequences of the rank: `xs |> List.first ?? 0` is `(xs |> List.first) ?? 0`, and `opt ?? d |> f` is `(opt ?? d) |> f`. An operator of a higher rank stays in its operand: `x ?? 0 > n` is `x ?? (0 > n)`, and `x ?? a || b` is `x ?? (a || b)`. `x ?? d escape { ... }` is `(x ?? d) escape { ... }`.
- `x ?? fail e` is `x ?? (fail e)`. The operand of that `fail` is an `or_expr`, so `x ?? fail e |> f` is `(x ?? fail e) |> f`, and `x ?? fail e ?? d` is `(x ?? fail e) ?? d`, whose fallback `d` applies to the contents of `x`, not to `x`.
- The lexer reads `??` as one token, longest match first: `x??? d` is `x`, `??`, `?`, `d`, a syntax error (E1101), written `x? ?? d`, and `x?T??0` is `x`, `?`, `T`, `??`, `0`, written `x?T? ?? 0`.
- Line continuation (`[lex.continuation]`): `??` at the start of a line is a binary operator, so it continues the previous line by rule 1, with or without `fail` after it.
- `emela fmt` places one space before and after `??`, as for the other binary operators (`[fmt.space]`, unchanged), and breaks it in the same places as `|>` (`[fmt.wrap]`).

### Meaning

`x ?? d` is a shorthand for `match`, where `v` is a fresh name that is not visible in `d`:

```emel
# x ?? d, x: Option[A]
x match {
  Some(v) -> v
  None    -> d
}

# x ?? fail e, x: Option[A]
x match {
  Some(v) -> v
  None    -> fail e
}
```

On `Result[A, F]`, `Ok(v)` produces `v`, and `Err(_)` produces `d` or fails with `e`, which discards the error of `Err`, as `Result.or` does.

When `d` has type `Option[A]` for `x: Option[A]`, or `Result[A, G]` for `x: Result[A, F]`, `x ?? d` keeps the value of `x` instead of taking out its contents: `Some(v)` produces `Some(v)`, `Ok(v)` produces `Ok(v)`, and `None` and `Err(_)` produce `d`. This is what lets `a ?? b ?? c`, read `(a ?? b) ?? c`, give the contents of the first of `a` and `b` that is present, or `c`.

- `x` is evaluated first, and `d` or `e` only when `x` is `None` or `Err(_)` (`[dyn.order]`).
- `??` does not apply to `Bool` (E3208): `flag || d` already gives `d` on `False`, and `if !flag { ... }` runs its block on `False`, for a given error (`if !flag { fail e }`) or for the errors and effects of a fallback (Alternative 6).
- The operand of `fail` in `x ?? fail e` is an error value, as for any `fail` (`[error.fail]`): a value that is not of an error type is E3202.
- When `x` has type `Never`, the whole has type `Never`, and `d` or `e` is never evaluated.
- The left operand is a value, not an expression that fails: when it is neither `Option`, `Result` nor `Never`, it is E3208. When postfix `?` applies to it and gives a type that the operator takes, the help suggests `?` first (`expr? ?? d`), or `?T?` naming an error of the left operand (`expr?T? ?? d`).
- `d` of an `x ?? d` in tail position is also a tail position (`[fn.loop]`), as a branch of a match is. `x`, the scrutinee, is not, and neither is `e`, the operand of a `fail`: a call to the name of a loop expression there is E3111.

### Typing rules

1. **`x ?? d`**:
   - If `x : Option[A] fails Ex uses Rx` or `x : Result[A, F] fails Ex uses Rx`, then `x ?? d` has the type of the match it stands for: for `d : D fails Ed uses Rd`, `x ?? d : T fails Ex | Ed uses Rx | Rd`, where `T` is the common type of `A` and `D` (`Never` disappears in the join), and an expected type of the whole is passed to `d`, as to the arms of a match (`[type.rules]`). `F` is not added.
   - So `opt ?? 42` with `opt: Option[Never]` has type `Int`, and `None ?? 0` where `Int64` is expected has type `Int64`.
   - If `d : Option[A]` for `x : Option[A]`, or `d : Result[A, G]` for `x : Result[A, F]`, then `x ?? d` has the type of `d`. `A` and `Option[A]` (or `Result[A, G]`) have no common type unless `A` is `Never`, where both rules give the type of `d`, so this rule gives a type only to programs that the rule above rejects.
   - If `x : Never fails Ex uses Rx`, then `d` is checked with no expected type, and `x ?? d : Never fails Ex | Ed uses Rx | Rd`.
   - Any other type of `x` is E3208. If the type of `x` is still an undetermined type variable after inference of the enclosing definition finishes, it is also E3208.
2. **`x ?? fail e`**:
   - It is `x ?? (fail e)`, typed by rule 1. `fail e` has type `Never` and adds the single error type `G` of `e` to its errors (`[error.fail]`), so for `x : Option[A]` or `x : Result[A, F]`, `x ?? fail e : A fails Ex | G | Ee uses Rx | Re`.

## Diagnostics

- [ ] `E3208`: the left operand of `??` is not `Option`, `Result`, or `Never`. For `Bool`, the help suggests `flag || d` when `d` has type `Bool`, `if !flag { fail e }` for `?? fail e`, and `if` otherwise. When postfix `?` applies to the left operand (`[error.escape]`) and gives a type that the operator takes, the help suggests `?` first (`expr? ?? d`), or `?T?` naming an error of the left operand (`expr?T? ?? d`)
- [ ] `E3111` (existing): a call to the name of a loop expression in the left operand of `??`, with a label that names the operator
- [ ] `W3203` (`option-error-operators`): the help suggests giving a named error in place of `!` with `opt ?? fail e` or `if !flag { fail e }`, besides `escape`

## Compatibility

- `??` is not a token today, so no program that compiles today changes meaning.
- The operator belongs to the experimental feature `option-error-operators`, and this proposal requires that one. Under it, `x??` is `x` followed by the token `??`, not two postfix `?`: postfix `?` twice is written `(x?)?`.
- `Option.or`, `Option.or_fail` and `Result.or` stay unchanged: as ordinary functions they can be passed as function values without writing an anonymous function.
- `[error.not]` keeps "there is no mapError": `x ?? fail e` does not see the error it replaces.
- Open proposals:
  - `predicate-function-names` (#619) reads `foo?` as one name, and lists `foo??bar` as a conflict with a `??` operator. If both land, `foo??bar` needs a rule.
  - `option-type-suffix` (#989) reports `Int??` in a type as E1114. With `??` as a token, that check sees one `??` token after the type rather than two `?`, so its rule names the `??` token too.

## Implementation

- Lexer: token `??`. Parser: `??` in `pipe_expr`, with an optional `fail` at the start of its right operand.
- Type checker: the rules above, with E3208 and its helps; the left operand of `??` is not a tail position for E3111; the help of W3203 names `?? fail e` and `if !flag { fail e }`.
- Lowering: expand `??` into `match`, with `fail` in the arm of `?? fail e`. No target needs a change at run time.

## Alternatives

1. **A separate binary divert operator `!!` (`x !! e`)** (an earlier version of this proposal):
   - `x !! e` would fail with `e` in place of `None`, `False` or `Err(_)`, pairing with postfix `!` as `??` pairs with postfix `?`: the first character would say where the absence ends, and a doubled character that the operator is given what replaces it.
   - Rejected because of its lexical costs, which `?? fail e` does not have: `!!` at the start of a line is two unary `!` and starts a new statement, so a given error could not end a pipeline broken before each operator; `opt!!` would read as `opt` followed by `!!`, so postfix `!` twice is `(opt!)!`; `!!x` would be two unary `!` in operand position and the binary operator after an operand; and `x!!! e` would read as `x !! (!e)`. `?? fail e` needs only an optional `fail` in the grammar, and `??` at the start of a line continues the previous one. On a `Bool`, which `!!` would also take, `if !flag { fail e }` writes the same.
   - `!!` on an expression that fails (`expr !! e` in place of the `Option.Missing` or `Bool.Unmet` that `expr` raises) was rejected before that, because only postfix `!` raises those two errors, so the left operand would almost always be `x!` or a block of `!`.
2. **Four operators `??`, `!!`, `?!` and `!?`, one for each combination**:
   - `expr ?! e` would fail with `e` in place of a failure, and `expr !? d` would give `d` in place of one.
   - Rejected because `expr? ?? fail e` and `expr? ?? d` already write those combinations, and because the tokens `?!` and `!?` would read the postfix chains of `option-error-operators` (`x!?`, `x?!`) as binary operators.
3. **`??` on an expression that fails (`expr ?? d` in place of the one error that `?` converts)**:
   - Rejected because the usual left operand of a fallback is an `Option` value (`List.find`, `Map.get`, `Env.get`), which `??` on a value takes without postfix `!`. A failing expression is written `expr? ?? d` or `expr?T? ?? d`.
4. **`??` only on a `Result` whose error opts in**:
   - An earlier version restricted `??` on `Result[A, F]` to an `F` that derives the marker trait `EscapeToResult`, so that an error not declared convertible to a value was not discarded.
   - Rejected because `option-error-operators` no longer has that trait: an error becomes `Err(_)` where `?T?` names it, so the use site already opted in, and a `Result` built by hand discards its error with `??` as with `Result.or`. Replacing an error that carries information with one that uses it is still written with `escape`, which names the constructor it replaces: `Int.parse(s) escape { ParseError(input:) -> fail Invalid(input:) }`.
5. **Other ranks**:
   - Below `|>` and right associative (an earlier version of this proposal): `opt ?? d |> f` would be `opt ?? (d |> f)`, which applies `f` only to the fallback, and compiles whenever the types agree.
   - Between `||` and `|>`, right associative: `opt ?? d |> f` would be `(opt ?? d) |> f`, but a fallback at the end of a pipeline would need parentheses: `xs |> List.first ?? 0` would be `xs |> (List.first ?? 0)`, a type error.
   - At the rank of `|>` without the typing rule for a right operand of type `Option[A]`: the chain `a ?? b ?? c` would be a type error, and would be written `a ?? (b ?? c)`.
   - At the rank of `||`, left associative together with it: left open (Open questions).
6. **`??` on `Bool`**:
   - Rejected because `||` already is the fallback of a `Bool`. Taking `True` as `Some(())` and `False` as `None`, `flag ?? d` with `d: Bool` would be what the typing rule for a right operand of type `Option[A]` gives: `flag` when it is `True`, and `d` otherwise. That is `flag || d`, which evaluates `d` only when needed (`[fn.operator]`). Taking out the contents instead, as postfix `!` does, `d` would have to be `()`, and `flag ?? d` would be `if !flag { d }`. A given error is `if !flag { fail e }`.
   - In the same reading, `a && b` is `{ a!; b! }?` when neither operand raises `Option.Missing`: `&&` continues while the values are present, as the statements of a block do, and `||` gives what replaces an absent one.
7. **Functions only (`Option.or`, `Option.or_fail`, a new `Bool.or_fail`)**:
   - They evaluate the fallback before the call, and need a pipe or nested calls inside `!` and `?` chains.
8. **A lazy fallback by a function value (`Option.or_else(opt, || compute())`)**:
   - Each call site writes a lambda, and the errors and effects of the fallback reach the caller through the hidden set variables of the parameter's function type (`[error.fails]`). The operator needs neither.
9. **A keyword `or` in place of `??` (`x or d`, `x or fail e`)**:
   - One form, whose right operand could start with `fail` as here, would write both the fallback value and the given error, and would remove the lexical clashes of `??` with `?` (`x? ?? d`, `x?T? ?? 0`, #619 and #989).
   - Rejected because a reserved word `or` would break programs that use `or` as an identifier, including the functions `Option.or` and `Result.or`. As a contextual keyword (`[kw.contextual]`), a line that starts with `or` would need a rule to tell a continuation of the previous line from a statement that starts with a variable `or`: `or -1` and `or (d)` read both ways. On a `Bool`, `a or b` would either be an error for `b: Bool`, or be a second spelling of `a || b`. It remains the candidate if the lexical clashes of `??` become a problem.
10. **`||` extended to `Option` and `Result` in place of `??`**:
    - `x || d` on `Option[A]` or `Result[A, F]` would give the contents or `d`, as `flag || d` gives `True` or `d`: `|>` would continue with a value that is present, and `||` would give what replaces an absent one. With the typing rule that `??` has for a right operand of type `Option[A]`, `a || b || c` would type, and `||` on a `Bool` would keep its meaning. `x || fail e` would give an error, with the operand of a `fail` written there restricted to an `and_expr`. No token would be added, and `||` on a value that is not a `Bool` is a type error today (E3001).
    - Rejected because `||` at the start of a line starts an anonymous function and does not continue the previous line (`[lex.continuation]`), so a fallback could not stand on its own line at the end of a pipeline broken before each operator, while `??` at the start of a line continues it. At its rank, below comparison and above `|>`, a fallback at the end of a pipeline would also need parentheses, and `x || d` on a value that is not a `Bool` would read as a logical or. Its left associativity would let a chain on an `Option[Bool]` fall through two levels of absence: for `ob: Option[Bool]`, `ob || f1 || f2` is `(ob || f1) || f2`, which goes on to `f2` when `ob` is `Some(False)`.
11. **The keyword `else` in place of `??` (`x else d`, `x else fail e`)**:
    - One form at the rank of `|>`, whose right operand could start with `fail`. `else` is already a reserved word (`[kw.reserved]`) and already continues the previous line (rule 3 of `[lex.continuation]`), so it would need no new token and no conflicts with `predicate-function-names` or `option-type-suffix`.
    - Rejected because `else` already follows the block of an `if` (`[grammar.expr]`): `if c { opt } else d` would attach `else` to `if` as a syntax error rather than `(if c { opt }) else d`, and `if opt else d { ... }` would read close to `if ... else`. Reusing `else` as a binary operator would also clash with other `else`-based control-flow forms (such as an `ensure ... else` statement), and on a `Bool`, `flag else d` would either be a special case for `Never` or a second spelling of `flag || d` (Alternative 6). The lexical costs of `??` (`x? ?? d`, `x?T? ?? 0`) are accepted instead.

## Prior art

- **Null coalescing** (C# and Swift `??`, Kotlin `?:`): gives a fallback for an absent value and evaluates it only when needed. Here `??` also applies to `Result`, and does not apply to a `Bool`.
- **Raising a given error on absence** (Kotlin `?: throw e`, Swift `guard let ... else { throw e }`): the same effect as `x ?? fail e`, written with the fallback operator and a throw expression. Here the error is checked in `fails`.
- **Catching an error and raising another** (a catch clause that throws a new exception): the general form, which `escape` provides. `expr? ?? fail e` and `expr?T? ?? fail e` restrict it to the one error that `?` converts, without access to the error it replaces.

## Open questions

- **Whether `??` takes the rank of `||` instead of `|>`**: this proposal gives it Rank 8, the rank of `|>`, so that a fallback can end a pipeline. At Rank 7, left associative together with `||` (`or_expr = and_expr { "||" and_expr | "??" [ "fail" ] and_expr }`), `??` would share the rank of `||`, the fallback of a `Bool` (Alternative 6). `|>` would stay the only operator of Rank 8, `opt ?? d |> f` would still be `(opt ?? d) |> f`, and `x ?? a || b` would be `(x ?? a) || b` rather than `x ?? (a || b)`. In exchange, a fallback could not end a pipeline without parentheses: `xs |> List.first ?? 0` would be `xs |> (List.first ?? 0)`, a type error (E3208), written `(xs |> List.first) ?? 0` instead, and `x |> f ?? d |> g` would be `x |> (f ?? d) |> g`.
- **Whether the right operand of `||`, and that of `&&`, may also start with `fail`**: `flag || fail e` is E1102 today, and is written `flag || (fail e)`. Allowing `"||" [ "fail" ] and_expr` would write a given error on a `Bool` as `?? fail e` writes it on an `Option` or a `Result`, with no change to typing: `fail e` has type `Never`, which `||` already takes. `"&&" [ "fail" ] cmp_expr` would come with it: `banned && fail Banned(id:)` fails with `Banned` when `banned` is `True`, the case that `||` writes negated (`!banned || fail Banned(id:)`). Its value is `False` whenever it completes, so it is written as a statement, whose value is discarded (`[fn.block]`); `banned && (fail e)` is accepted today, so typing does not change either. Whether they belong to the experimental feature or to the language without it is part of the question. The author prefers `if` for both (`if !flag { fail e }`, `if banned { fail e }`), the form of `[fn.if]`, so the helps of this proposal suggest `if`, and dropping the parentheses would mainly serve code that already writes `||` or `&&` there. The reason that `|| fail e` reads worse than `?? fail e`: taking `Bool` as `Option[()]`, the counterpart of `opt ?? fail e` on a `Bool` gives the contents `()` on `True`, so it is a statement, which is `if !flag { fail e }` (Alternative 6). `flag || fail e` gives `True` instead, a value with no use, because `||` is a logical or whose right operand may have type `Never`, not an operator that replaces an absence. `&& fail e` gives a constant `False` in the same way. `||` also fails on the negation of the condition written, and `&&` on the condition itself, while `??` has only absence to replace. `?? fail e` gives the contents of `x`, which the code goes on to use, so it stays an expression. `ensure` (#1054) also writes the `||` form, as a statement that ends the block (`ensure c else { fail e }`).

## Decision
