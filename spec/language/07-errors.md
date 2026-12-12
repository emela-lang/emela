# 7. Errors `[error]`

There are only two tools for handling errors: `fail` and `escape`. A failure propagates to the caller when nothing is written, and handling it with escape turns it back into an ordinary value.

## 7.1 error declarations `[error.decl]`

```emel
error NotFound(id: Int)
error Unauthorized
error DbError(message: String) derive Show
```

- Errors are identified by their tag names. Fields are values and play no part in identification. `NotFound(id: 1)` and `NotFound(id: 2)` are the same error.
- The errors a function can raise appear in its type as a set of tags, E. Because it is a set, order and duplicates have no meaning.
- The error set is the only place in the language where a union appears.
- An error declaration, like a type, defines a type and a constructor with the same name. `NotFound(id: 1)` is an ordinary value of type `NotFound`, and it MAY be bound to a variable, passed to a function, or put in a data structure.
- A union of errors is not a type. A type for a value that is "either NotFound or DbError" cannot be written as `NotFound | DbError`, so only a single error type can be handled as a value.
- Experimental (`named-error-sets`). A named error set (below) gives such a value a type, for a set of errors declared with a name.
- An error declaration can also have derive, like a type (10.5). An error that reaches main or a test is displayed with the Show of its type (13.3, 14.3).

```emel
error Timeout(ms: Int) derive Show
error Closed derive Show
error QueryFailed(sql: String, message: String) derive Show

pub error DbFailure = Timeout | Closed | QueryFailed derive Show
```

- Experimental (`named-error-sets`). `error F = A | B` declares a named error set F. Each name after `=` is an error or another named error set. The members of F are the errors it names, with each named error set among them replaced by its members. The members form a set, and their order has no meaning. The errors and named error sets that F writes after `=` are the items of F; they, in the order written, give the structure of a derived implementation (10.5). A named error set has no type parameters, no fields and no tag of its own. It MAY have a single member, and it is still a type distinct from the type of that member.
- Experimental (`named-error-sets`). A name after `=` that is neither an error nor a named error set is E2106. A named error set that names itself, directly or through other named error sets, is a compile error (E3210). The name of an item is the name with which F writes it, without its module (`NotFound` for `Users.NotFound`). Two items of F MUST NOT have the same name (E3211): neither the same error or named error set written twice, nor errors of the same name from two modules. The items give the structure of a derived implementation, in which the name of an item identifies it (Encode, Decode and Shaped), and a list that gives structure names each of its entries once, as the traits of a derive (10.5) and the effects of a handler (8.4) do. Errors of the same name MAY be members of F through different items: with `error UserErrors = Users.NotFound` and `error OrderErrors = Orders.NotFound`, `error Failure = UserErrors | OrderErrors` has both. Two items of F MUST NOT share a member (E3215), because the member would then have two places in the structure of a derived implementation: in `error F = Closed | Transient`, where Transient also has Closed, Closed would go through both items. In an error set written elsewhere the overlap stays allowed (`fails ReadFailure | WriteFailure`). An error whose fields record a capability (9.4) cannot be a member (E3213), because a value of the named error set would have to carry the set that the capability records.
- Experimental (`named-error-sets`). In an error set, a named error set stands for its members (7.4): `fails DbFailure` is `fails Timeout | Closed | QueryFailed`. It adds no tag, so escape removes and keeps the tags of its members (7.3), and an error that reaches main or a test is a member, displayed as that member.
- Experimental (`named-error-sets`). A named error set is also a type. A value of F is a value of one of its members, and it knows which one. As a constructor, F has one positional field: `F(e)` takes one positional argument and a pattern `F(p)` one positional pattern, under the rules for constructors (6.2, 6.5). `F(e)` makes a value of F from `e`, whose type MUST be a member of F, or a named error set whose members are all members of F (E3212). When `e` has type Never, `F(e)` has type F and nothing is required of it. At run time the value is the value of `e`, unchanged. Only its type changes: as a value of F it has the implementations of F (10.2) and the methods of the module of F (9.4), not those of its member. `F` written without a call is a function value of type `fn(T) -> F`, with the same requirement on T (6.1). When the type of the argument is not yet determined, the requirement is checked once it is; if it is not determined within the function, it is a compile error that asks for a type annotation (E3214).
- Experimental (`named-error-sets`). A value of F is taken apart with match, by the constructor patterns of its members, and with `G(p)` for a named error set G whose members are all members of F (6.5). It is raised with `fail` (7.2), and an escape arm `F(p)` handles every member of F (7.3).
- Experimental (`named-error-sets`). A named error set adds no rule of visibility. A `pub` named error set MAY name members that are not `pub`, as a `pub` function MAY fail with an error that is not `pub`. Outside the module such a member cannot be written in a pattern (E2104), so a match there on a value of F needs another arm for it (`_`), and an escape arm `F(p)` still handles it.
- Experimental (`named-error-sets`). Only the declaration of a named error set needs the feature. A Pome without the feature uses the named error sets of its dependencies as if the feature were enabled: every rule of the feature applies to them there, in `fails`, as types, in `F(e)`, in escape, match and `fail`, and in their derived implementations (`[module.pome]`).

## 7.2 fail `[error.fail]`

```emel
fail NotFound(id:)
```

`fail e` ends the current computation with the error `e`. The type of `e` MUST be an error type. The type of the expression is Never, and the tag of the type of `e` is added to E.

When a type parameter is used both as the type of a value (`err: E`) and as an error set (`fails E`), that type parameter is inferred as a single error type. The same holds when the type of `e` is a type variable that is not yet determined: the type of `fn raise(err) { fail err }` is `∀ E, A. fn(E) -> A fails E`. Passing a type that is not an error to `fail`, and instantiating a type parameter for a single error type with a type that is not an error, are compile errors (E3202; for instantiation, the diagnostic points at the call). Passing a value of type Never to `fail` adds nothing to E.

```emel
fn or_fail[A, E](opt: Option[A], err: E) -> A fails E {
  opt match {
    Some(a) -> a
    None    -> fail err
  }
}

user = users.find(id) |> Option.or_fail(NotFound(id:)) # E = NotFound
```

- Experimental (`option-error-operators`). Writing a type parameter as the second type argument of `Result` (`Result[A, E]`) also infers that type parameter as a single error type, even when it does not appear in a `fails` clause (`[api.result]`).
- Experimental (`named-error-sets`). A value of a named error set F (7.1) is a value of an error type. `fail f` with `f: F` raises the member that `f` holds, and adds every member of F to E, because which member `f` holds is not known statically. Every member is added even where only some of them can occur: `fail DbFailure(Timeout(ms: 1))` adds every member of DbFailure, and `fail Timeout(ms: 1)` only Timeout. A `fail` whose operand is a call `F(e)` is warned about when F has a member that the type of `e` does not have (W3202), with the help `fail e`. To add fewer, hold the value as a named error set with fewer members, or take it apart first: in `f match { Transient(t) -> fail t, ... }`, the `fail t` adds only the members of Transient.
- Experimental (`named-error-sets`). A type parameter for a single error type MAY be instantiated with a named error set F. As the type of a value it is then F, and as an error set it stands for the members of F: `Option.or_fail(opt, DbFailure(Closed))` has `fails DbFailure`. Inside a generic function nothing changes: the type parameter is opaque, and escape removes nothing from it.
- Experimental (`named-error-sets`). A set of errors is never inferred to be a named error set. A type parameter for a single error type that is unified with a set of two or more tags is a compile error, as without the feature, even if a named error set has exactly those members.

## 7.3 escape `[error.escape]`

```emel
# Recover: turn it back into an ordinary value
user = find_user(id) escape {
  NotFound(_) -> guest_user()
}

# Handle only some: DbError propagates to the caller
data = load(id) escape {
  NotFound(_) -> default_data()
}

# Turn it into another error
data = load(id) escape {
  DbError(message:) -> fail Unavailable(reason: message)
}

# Handle it as a value
found = Some(find_user(id)) escape {
  NotFound(_) -> None
}

# Fall back to a default on any error
config = load_config(path) escape {
  _ -> default_config()
}

# Turn any error into a defect
config = load_config(path) escape {
  _ -> panic("the bundled config must load")
}

# Fall back on any error of a function received as an argument
# E is written: the hidden set variable of `fn() -> A` would stay in the E of or_else (7.4)
fn or_else[A, E](f: fn() -> A fails E, default: A) -> A {
  f() escape { _ -> default }
}
```

- `expr escape { arms }` handles errors raised while evaluating the expression. The pattern of an arm MUST be an error constructor or the wildcard `_`. A variable cannot be written, because a value that can be any of the errors reaching the arm has no type (7.1). A constructor that is not an error at the top level is E2106, and a variable or `_` with a guard is E3203. An escape with such a mistake is checked further as if it handled all the errors of the original expression (E3201 is not reported in addition). Exhaustiveness of the arms is not required.
- An arm that handles an error the original expression cannot raise gets a warning (W3201). If an arm for the same error is covered by the arms above it, it is warned about as a redundant arm (W3101). Both checks also apply to arms that handle only some values. They are checked only when the E of the original expression contains no opaque set variable.
- The result of an arm MUST have the same type as the original expression, or be Never (`fail` or `panic`). When the type of the original expression is Never, the common type of the arms is the type of the whole.
- The tags handled by the arms are removed from E. The tags not handled propagate as they are.
- A tag is removed only when the arms without guards for that error together handle all values of that error (`NotFound(_)`; two arms `Flag(on: True)` and `Flag(on: False)` also work). If there are only arms that handle some of the values (`NotFound(id: 1)`, arms with guards), the tag stays in E, and values that match no arm propagate to the caller as errors.
- An arm `_` handles every error that reaches it, and removes every tag and every set variable, opaque or not, from E. Arms below it are warned about as redundant (W3101), whether or not the E of the original expression contains an opaque set variable, and such an arm does not also get W3201. `_` cannot have a guard.
- `_` discards the error. Use it when the error itself is not needed: to fall back to a default value, to do nothing, or to turn the failure into a defect with `panic`. To look at the error, handle it by its constructor.
- A defect and an interruption are not errors, so `_` does not handle them (7.5, 11.5).
- Errors raised in an arm are added to E.
- When the E of the expression contains an opaque set variable (a set type parameter `E`, the hidden set variable of a parameter's function type, a type parameter for a single error type, or the set variable of a definition being generalized), escape removes nothing from that variable. From sets being inferred within the same function (such as the E of a local function), tags are removed exactly. At run time the arm does handle that tag, but in the type the variable remains.
- To remove a tag exactly in the type as well, write the tag to handle in the function type (`fails Timeout | E`, 7.4). A written tag is outside the set variable, so escape removes it.

```emel
# The E of f is the hidden set variable ε. After escape the type is still ε (Timeout can remain)
fn retry[A](f: fn() -> A) -> A {
  f() escape { Timeout(_) -> f() }
}

# Writing out Timeout removes the Timeout of the first call from the type as well
fn retry[A, E](f: fn() -> A fails Timeout | E) -> A fails Timeout | E {
  f() escape { Timeout(_) -> f() } # the E of the escape is E, and the second f() gives Timeout | E
}
```

- At the call site the set is determined, so escape in everyday code is always exact. The difference appears only inside generic functions that take functions.
- Experimental (`option-error-operators`). Postfix `?` has two forms, each a shorthand for an `escape` around `expr` that catches one error `T` of the error set `E` of `expr`. Only `T` is caught and removed from `E`; all other tags propagate, defects and interruptions are not caught, and nothing is removed from opaque set variables.
  - `expr?T?`, where `T` is the name of an error type written as in a fails clause (`?ParseError?`, `?Json.SyntaxError?`; a name of another kind, including a type parameter, is E2106), wraps normal completion in `Ok(v)` and the raised `T` in `Err(e)`. Only the name is written, with no fields, pattern or guard. Any error type can be named: naming it at the use site opts it in, and `Result` keeps every field of the error. When `E` contains no opaque set variable and does not contain `T`, W3201 is reported, as for an escape arm.
  - `expr?` catches `Option.Missing` or `Bool.Unmet`, the errors of the modules `Option` and `Bool` that postfix `!` raises (`[api.option]`, `[api.bool]`), when exactly one of them is a concrete tag in `E` (neither is E3205; both is E3206). For `Option.Missing`, it wraps normal completion in `Some(v)` and `Option.Missing` in `None`; for `Bool.Unmet`, it requires `expr` to have type `()` or `Never` (E3207) and produces `True` on normal completion or `False` when `Bool.Unmet` is raised. Only these two errors, which have no fields, become `None` and `False`, so `?` never discards the fields of an error.
- Experimental (`option-error-operators`). Postfix `!` on a value of type `Option[A]`, `Result[A, E]`, or `Bool` is a shorthand for `match` followed by `fail`: `Some(v)` / `Ok(v)` produces `v`, `True` produces `()`, `None` fails with `Option.Missing`, `Err(e)` fails with `e`, and `False` fails with `Bool.Unmet`. On `Never`, postfix `!` evaluates to `Never` without adding an error (`[type.rules]`).
- Experimental (`option-error-operators`). Postfix `!` is the divert operator, and postfix `?` the rejoin operator, named by where the absence of a value (`None`, `False` or `Err(e)`) ends. `!` diverts the absence out of normal completion into `fails`, as `Option.Missing`, `Bool.Unmet` or `e`, and `?` rejoins an error to normal completion, as `None`, `False` or `Err(e)`. Neither changes what it moves: `Option.Missing` and `Bool.Unmet` have no fields, just as `None` and `False` carry nothing, and `Err(e)` and the raised `e` carry the same `e`.

```emel
# Hold the failure as a value of the named error set DbFailure (7.1)
fn attempt(sql: String) -> Option[DbFailure] {
  {
    _ = query(sql)
    None
  } escape {
    DbFailure(f) -> Some(f)
  }
}
```

- Experimental (`named-error-sets`). The pattern of an arm MAY also be `F(p)` for a named error set F (7.1). It handles every member of F that reaches it and matches `p` against the error as a value of F, so `F(f)` binds the error as a value of F, and `F(_)` handles the same errors without binding them. `p` MAY be any pattern for a value of F (6.5): `F(Timeout(_))` handles only Timeout. `F(p)` does not take apart a field, as a constructor pattern does: it tests that the error is a value of F, and matches `p` against that value.
- Experimental (`named-error-sets`). For removing tags, an arm `F(p)` counts as an arm for each member of F with the values that `p` matches. A member is removed when the arms without guards together handle all its values, as for any error: an arm `F(f)` or `F(_)` without a guard removes every member of F, and an arm with a guard removes nothing. Nothing is removed from an opaque set variable.
- Experimental (`named-error-sets`). At run time an arm `F(p)` handles a member of F that reaches it from an opaque set variable as well, because a member has one type and the value is a value of F whichever member it is.
- Experimental (`named-error-sets`). W3201 and W3101 apply to an arm `F(p)` as to the arms for the members it counts as: W3201 when the original expression can raise none of the members whose values `p` can match (`DbFailure(Timeout(_))` where only Closed can be raised), and W3101 when the arms above it cover every value that it matches (`DbFailure(Timeout(ms: 1))` below `Timeout(ms: 1)`). An arm for a member below an arm `F(f)` without a guard is redundant (W3101).
- Experimental (`named-error-sets`). In `expr?T?` (`option-error-operators`), `T` MAY also name a named error set F. `expr?F?` is `Ok(expr) escape { F(f) -> Err(f) }`: it has type `Result[A, F]`, and it removes from the concrete tags of E every member of F that E has, as the arm `F(f)` does, and nothing from an opaque set variable. At run time it also catches a member of F that reaches it from an opaque set variable. As for `?T?`, W3201 is reported when E contains no opaque set variable and no member of F, and not when it contains only some of them: with `fn ping() -> () fails Timeout`, `ping()?DbFailure?` has type `Result[(), DbFailure]` without a warning.
- Experimental (`named-error-sets`). `expr?T?` that names a member of F, and `expr?`, read a named error set in E as its members (7.4): with `fails DbFailure`, `?Timeout?` gives `Result[A, Timeout]` and leaves `Closed | QueryFailed` in E, and `expr?` finds `Option.Missing` or `Bool.Unmet` among the members of a named error set as among the other concrete tags.

```emel
# find_user(id: Int) -> User fails DbFailure | NotFound
# A failure of DbFailure becomes Err(f); NotFound still propagates
fn lookup(id: Int) -> Result[User, DbFailure] fails NotFound {
  find_user(id)?DbFailure?
}
```

## 7.4 Rules for the fails annotation `[error.fails]`

In a function declaration, the way the return value is written determines how errors are treated.

| Written as | Meaning |
|---|---|
| Return type omitted | E is inferred. Errors propagate as they are |
| `-> T` | Forces no errors. An unhandled error in the body is a compile error |
| `-> T fails NotFound` | Forces the errors to be exactly this set |

Multiple errors are listed separated by vertical bars. Error tags and type parameters that stand for error sets MAY be mixed.

Experimental (`named-error-sets`). The name of a named error set (7.1) MAY also be written, and stands for its members: `fails DbFailure | NotFound` is `fails Timeout | Closed | QueryFailed | NotFound`. A written set is the same set whether its members are written one by one or through a named error set.

```emel
fn load(id: Int) -> User fails NotFound | DbError { ... }
fn retry[A, E](f: fn() -> A fails Timeout | E) -> A fails Timeout | E { ... }
```

`Timeout | E` is the union of the tag Timeout and the set variable E. Written in the function type of a parameter like this, the errors of the passed function other than Timeout become E. A function that does not raise Timeout MAY be passed.

In a function type written in a parameter position, omission means something different. `fn(A) -> B` means "it can fail with anything, and the errors propagate to the caller". To limit it to functions that do not fail, write `fails {}` (9.2).

The E of a function with a written return type is the written fails clause plus the errors from calling the parameter functions (the hidden set variables of the parameters' function types). Hidden set variables cannot be written, so even with `-> T` the errors of the parameter functions propagate.

```emel
# E is the errors of f. Not a compile error even with -> Int
fn twice(f: fn() -> Int) -> Int { f() + f() }
```

The hidden set variable of a function that a parameter function receives (the inner one in `f: fn(fn() -> A) -> B`) is opaque from the body, so passing a function that fails there is a compile error (E3201).

An error not included in the E of the declaration is E3201. The diagnostic points, for each error, at the first expression that raised it. The first expression is found by following, in written order, the subexpressions whose E contains that error, down to an expression that cannot be followed further (a `fail` or a call). Multiple errors raised from the same expression are reported as one.

- Experimental (`option-error-operators`). Every postfix `!` raises the same `Option.Missing` or `Bool.Unmet`, so postfix `?` cannot tell one that a `!` in its operand raised from one that a called function let through (`[error.escape]`). When the E of a public declaration has either of them as a concrete tag, W3203 is reported: the E of a `pub fn` (its fails clause, or the E inferred when the clause is omitted, `[module.pub-signature]`), and the `fails` of a function of a `pub` trait (`[trait.effects]`) and of an operation or a handler member of a `pub` effect (`[effect.decl]`). Only the E of the declaration itself is checked, not the fails of the function types in its parameters or return type, and an error set type parameter is not a concrete tag.
- Experimental (`named-error-sets`). W3203 also finds `Option.Missing` and `Bool.Unmet` among the members of a named error set that a fails clause writes (7.1), and then points at the name of the named error set.

## 7.5 defect `[error.defect]`

A defect represents a mistake in the program or an unrecoverable abnormal condition. It does not appear in types and cannot be handled with escape.

| Source | Example | Example message |
|---|---|---|
| `panic(message)` | A branch that should be unreachable | The message itself. For `todo()`, `not yet implemented` |
| A failed `assert` | Verification in a test | `assertion failed: ...` (13.2) |
| Integer division by zero | `1 / 0` | `division by zero` |
| An exception thrown by an external function | A throw in JS | `TypeError: bad` (12.5) |
| A failed conversion from Float to Int | `Float.floor(NaN)` | `cannot convert NaN to Int` |
| A negative shift amount | `Int.shift_left(1, -1)` | `negative shift amount: -1` |
| A value that matches no match arm | When it slips past the exhaustiveness check | `unreachable: no match arm matched` |
| A second resume | The same continuation was resumed twice | ``resume called twice in operation `sleep` of handler `SystemClock` `` (`[dyn.suspend]`) |
| A call to an external function without a target annotation | An external function reached from a public fn | ``external function `console_log` is not available on this target`` (`[ext.decl]`) |

Whether resource exhaustion is a defect is implementation-defined (`[dyn.memory]`); programs MUST NOT depend on its classification.

The wording of the messages, like the diagnostics in Appendix A, is not part of the specification and MAY change for improvement.

- Even when a defect happens, the release of handlers runs (Chapter 14).
- A defect can be observed only at a boundary. A boundary is the top level of the program, the test runner, or `Exit.attempt` (11.5).
- To turn an expected error into a defect, call panic in an escape arm. The conversion in the other direction is possible only at a boundary.
- When a defect reaches the top level of the program, `emela run` prints one line `defect: <message>` to standard error and exits with exit code 101.

## 7.6 What Emela does not have `[error.not]`

There is no try / catch or mapError. Unless `option-error-operators` is enabled, there is no Result type or `?` operator, and conversion from an Option to a failure is written with an ordinary function such as `Option.or_fail(opt, NotFound(id:))`.

- Experimental (`option-error-operators`). `Result[A, E]` (`[api.result]`) and postfix `?`, `?T?` and `!` are provided for local conversion between values and `fails`. Standard library APIs continue to use `fails` rather than returning `Result` (`[lib.api-rules]`).
