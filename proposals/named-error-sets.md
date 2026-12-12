---
title: Named error sets, an error declaration that is a set of errors and a type
authors: [somnicattus]
status: draft
issue:
touches: [intro.experimental, lex.continuation, grammar.decl, module.resolution, fn.decl, fn.match, error.decl, error.fail, error.escape, error.fails, type.inference, type.rules, trait.derive, trait.builtin, dyn.error, fmt.decl, lsp.hover, diag.list]
requires: []
related: [variant-qualified-by-type, option-error-operators]
---

# Named error sets, an error declaration that is a set of errors and a type

## Summary

Adds a form of the error declaration, `error F = A | B`, which names a set of existing errors (a named error set):

```emel
error DbFailure = Timeout | Closed | QueryFailed
```

The name stands for the set in a `fails` clause (`fails DbFailure` is `fails Timeout | Closed | QueryFailed`), and it is also a type: a value of `DbFailure` is a value of one of its member errors. `DbFailure(t)` makes a value of `DbFailure` from a value `t` of a member. An escape arm `DbFailure(f)` handles every member error at once and binds it as one value, `fail f` raises the member error that `f` holds, and `match` on `f` takes it apart with the constructors of the member errors. With `option-error-operators`, `expr?DbFailure?` turns the member errors into `Err(f)` of a `Result[A, DbFailure]`. No new tag is introduced: the tags in E are still those of the member errors, so handling one of them (`Timeout(_)`) removes exactly that tag.

A value of "one of several errors" has no type today (`[error.decl]`), which is why an escape arm cannot bind a variable (`[error.escape]`). A named error set gives that value a type, for the sets of errors that a program names, and only for those.

The declaration lands as the experimental feature `named-error-sets` (`[intro.experimental]`).

## Motivation

### 1. Holding and collecting errors of several kinds

Collecting the failures of several steps needs a value for each failure. Today there are two ways: the first is long, and the second gives a value that cannot be matched, compared, encoded or decoded.

A local enum that wraps each error, with one escape arm per error that rebuilds the value to put it into the enum, and the reverse `match` to raise it again:

```emel
enum Failure {
  Missing(NotFound)
  Db(DbError)
} derive Show

fn attempt(i: Int) -> Option[Failure] {
  {
    _ = step(i)
    None
  } escape {
    NotFound(id:)     -> Some(Missing(NotFound(id:)))
    DbError(message:) -> Some(Db(DbError(message:)))
  }
}

fn raise(f: Failure) -> Never fails NotFound | DbError {
  f match {
    Missing(e) -> fail e
    Db(e)      -> fail e
  }
}
```

Or `Cause` values from `Std.Exit.attempt` (`[api.std.cause]`), as in `error Aggregate(causes: List[Cause[NotFound | DbError]])`. A `Cause` does not give out its error: it can be shown as text, asked for its kind, or raised again and caught with escape. It has no Eq, Encode or Decode, an error holding it cannot derive Show, and it also holds defects.

With a named error set:

```emel
error Failure = NotFound | DbError derive Show, Encode, Decode

error Aggregate(errors: List[Failure]) derive Show, Encode, Decode

fn attempt(i: Int) -> Option[Failure] {
  {
    _ = step(i)
    None
  } escape {
    Failure(f) -> Some(f)
  }
}

fn raise(f: Failure) -> Never fails Failure {
  fail f
}
```

### 2. The failures of one module, under one name

A module whose operations can fail in several ways lists its errors in every signature (`fails Timeout | Closed | QueryFailed`), and a caller that wants to keep "whichever of these happened" has no type for it. Making one error with a field for the kind gives one name, but then every kind carries the same fields, and handling one kind is a guard or a nested pattern instead of a constructor. A named error set gives the set a name and a type, and keeps each error a tag of its own:

```emel
error Timeout(ms: Int)
error Closed
error QueryFailed(sql: String, message: String)

pub error DbFailure = Timeout | Closed | QueryFailed derive Show

pub fn query(sql: String) -> List[Row] fails DbFailure { ... }

rows = query(sql) escape {
  Timeout(_) -> []
} # fails Closed | QueryFailed
```

## Proposal

The declaration lands as the experimental feature `named-error-sets` (`[intro.experimental]`). Every rule below applies only to a Pome or a run that enables it. Without it, `=` after the name of an error declaration stays a syntax error (E1109).

### Syntax

Extend `error_decl` in `[grammar.decl]`:

```ebnf
error_decl   = "error" type_name [ "(" [ fields ] ")" ] [ derive ]
             | "error" type_name "=" type_ref { "|" type_ref } [ derive ]
```

- What follows the name tells the two forms apart: `=` declares a named error set, and anything else an error, as today. `=` cannot follow the name of an error declaration today, so no program that parses today changes meaning.
- Each `type_ref` names an error or another named error set. A named error set has no type parameters and no fields of its own.
- A named error set MAY have a single member (`error MyFailure = SyntaxError`). It is still a type of its own, distinct from the member's type, so adding members later does not change what a value of it is.
- In a `fails` clause the name is the same set as its members, while as the type of a value it is a closed sum of the members, made with `F(e)`. It is therefore not an alias in the sense of the transparent type aliases proposed in issue #375 (`type X = T`, no constructor, no derive, no patterns): it is transparent only as an error set, and as a type it has `F(e)`, derive and patterns, because there is no type of a union for it to stand for.
- The escape arm `F(f)` and the expression `F(e)` use the existing grammar of patterns (`type_ref "(" pat_args ")"`, `[grammar.pattern]`) and calls.
- The list MAY continue on the next line with a `|` at its start, as the error set of a fails clause does (rule 5 of `[lex.continuation]`): no declaration starts with `|`, so the reading is not ambiguous.
- `emela fmt` writes one space around `=` and each `|`, and does not break the `|` sequence, as it does not break the `|` sequence of `fails` (`[fmt.signature]`); a list written over several lines is put on one line. `derive` follows `[fmt.decl]`.

### Meaning

#### Members

- The members of a named error set are the errors it names, with each named error set among them replaced by its members. The members form a set, and their order has no meaning. Everything about errors (`fails`, escape, `fail`, the exhaustiveness of match) uses this set.
- The errors and named error sets that a named error set writes after `=` are its items. The items, in the order written, give the structure of its derived implementations (below). Only derive sees the structure; the members do not.
- A name that is neither an error nor a named error set is E2106, as a name of the wrong kind is elsewhere (`[module.resolution]`). A named error set that names itself, directly or through other named error sets, is a compile error (E3210).
- The name of an item is the name with which the named error set writes it, without its module (`NotFound` for `Users.NotFound`). Two items MUST NOT have the same name (E3211): neither the same error or named error set written twice, nor errors of the same name from two modules. The items give the structure of the derived implementations, in which the name of an item identifies it (Encode, Decode and Shaped), and a list that gives structure names each of its entries once, as the traits of a `derive` (E3305) and the effects of a handler (E4012) do. Errors of the same name MAY be members through different items:

```emel
error UserErrors = Users.NotFound
error OrderErrors = Orders.NotFound
error Failure = UserErrors | OrderErrors # members: Users.NotFound, Orders.NotFound
```

- Two items MUST NOT share a member (E3215): in `error F = Closed | Transient`, where `error Transient = Timeout | Closed`, Closed would go through two items, and in `error FileFailure = ReadFailure | WriteFailure`, where both have Io, so would Io. Such a member would have two places in the structure of the derived implementations and nothing to choose one of them by, which is also why an item cannot be written twice (Alternative 13). The overlap is removed by naming each member through one item (`error F = Transient`, `error FileFailure = NotFound | Io | Full`). So the item that a member goes through is decided by the member. In an error set written elsewhere the overlap stays allowed: `fails ReadFailure | WriteFailure` is a set.
- An error whose fields record a capability (`[type.rules]`, as in `error Leak(f: Task[Int])`) cannot be a member (E3213). Such an error has a hidden set type parameter that it records in its tag, and a value of the named error set would have to carry that set.
- A named error set is in the types namespace and the constructors namespace, as an error is (`[module.resolution]`).

#### As a set in `fails`

- In a `fails` clause, and wherever an error set is written, the name of a named error set stands for its members (`[error.fails]`). `fails DbFailure | NotFound` is `fails Timeout | Closed | QueryFailed | NotFound`.
- A named error set adds no tag. Escape removes and keeps the tags of its members as it does today.
- An E is displayed by its tags (`[type.inference]`), so a named error set is not displayed in place of its members, even when E has exactly its members. As the type of a value it is displayed by its name (`f: DbFailure`). Hover on its name shows the declaration without derive (`[lsp.hover]`).

#### As a type

- A named error set is a type. A value of it is a value of one of its members, and it knows which one.
- As a constructor, `F` has one positional field: `F(e)` takes one positional argument and a pattern `F(p)` one positional pattern, under the rules for constructors (`[fn.args]`, `[fn.match]`), so `F()`, `F(a, b)` and `F(x: e)` are errors as for any such constructor (E3101, E3103), and the pattern `F(..)` is `F(_)`.
- `F(e)` makes a value of `F` from `e`, whose type MUST be a member of `F` or a named error set whose members are all members of `F` (E3212). When `e` has type Never, `F(e)` has type `F` and nothing is required of it.
- At run time the value of `F(e)` is the value of `e`, unchanged. Only its type changes: as a value of `F` it has the implementations of `F` (`[trait.impl]`) and the methods of the module of `F` (`[type.rules]`), not those of its member. A named error set is therefore a type whose values are the values of other types, and what it changes is which implementations and methods apply to them. It has no field that can be accessed: its one field is positional.
- `F` written without a call is a function value of type `fn(T) -> F`, with the same requirement on `T` (`[fn.decl]`): `List.map(timeouts, DbFailure)`. When the type of the argument (of `e`, or of the parameter of the function value) is not yet determined, the requirement is checked once it is. If it is not determined within the function, it is a compile error that asks for a type annotation (E3214).
- `fail f` with `f : F` raises the member error that `f` holds. Its E gets every member of `F`, because which member `f` holds is not known statically (`[error.fail]`). Every member is added even where only some of them can occur, also for `fail DbFailure(Timeout(ms: 1))`, whose type is `DbFailure` (`fail Timeout(ms: 1)` adds only Timeout); a `fail` whose operand is a call `F(e)` is warned about when `F` has a member that the type of `e` does not have (W3202), with the help `fail e`. Where `F` adds nothing (`error Single = Timeout`, or `e` of a named error set with the same members), there is no warning. So a value that is raised again is best held as a named error set with only the members it can hold. A value of `F` can also be narrowed first: in `f match { Transient(t) -> fail t, ... }`, the `fail t` adds only the members of `Transient`. Raising one member without rebuilding it, as `Timeout(ms:) -> fail Timeout(ms:)` does, needs a pattern that binds the whole member value ("Not in this proposal").
- `match` on a value of `F` takes it apart with the constructors of its members: `f match { Timeout(ms:) -> ..., Closed -> ..., QueryFailed(..) -> ... }`. The arms are checked for exhaustiveness over the members, and the examples of missing patterns are those of the members (`[fn.match]`). A constructor pattern destructures the member; binding the member itself as a value of its own type is left to a separate proposal ("Not in this proposal"). A pattern `G(g)`, where `G` is a named error set whose members are all members of `F`, matches when the member is one of `G`'s and binds it as a value of `G`.
- Besides an escape arm, `G(p)` is a pattern only for a value whose type is a named error set, at any depth (`Aggregate(errors: [Transient(t), ..])`): only there is which member the value holds decided at run time. For a value of any other type, including a member of `G`, it is a type mismatch (E3001), although `G(e)` accepts such a value as an expression.
- A type parameter that stands for a single error type (`[error.fail]`) MAY be instantiated with a named error set. In a `fails` clause the parameter then stands for the members, and `fail` of a value of it raises the member the value holds: `Option.or_fail(opt, Failure(e))` has `fails Failure`. This is the reading of a named error set in each place, so no rule changes for generic code: an escape inside it still removes nothing from the parameter, which is opaque.
- A set of errors is never inferred to be a named error set. A type parameter for a single error type that is unified with a set of two or more tags stays a compile error, even if a named error set has exactly those members.
- A member value is not converted to `F` implicitly. Where `F` is expected, `Timeout(ms: 1)` is a type mismatch, and is written `DbFailure(Timeout(ms: 1))`. There is no subtyping between `F` and its members.

#### Pomes with different settings

- Only the declaration of a named error set needs the feature. A Pome without the feature uses the named error sets of its dependencies as if the feature were enabled: every rule of the feature applies to them there, in `fails`, as types, in `F(e)`, in escape, match and `fail`, and in their derived implementations. `[module.pome]` asks a feature that changes meaning across Pome boundaries to say this; a dependency can then put a named error set in its public signatures without asking its users to enable the feature.

#### Visibility

- A named error set adds no rule of visibility. A `pub` function MAY already fail with an error that is not `pub`; a `pub` named error set MAY likewise name members that are not `pub`. Outside the module such a member cannot be written in a pattern (E2104), so a `match` there on the named error set needs `_` for it, the example of a missing pattern for it is `_`, as for the hidden constructors of an opaque type, and an arm `F(f)` still handles it.

#### escape

- An escape arm `F(p)`, where `F` is a named error set, handles every member of `F` that reaches it and matches `p` against the error as a value of `F` (`[error.escape]`). `F(f)` binds the error as a value of `F`; because the value has one type, this does not need a type for "one of several errors". `F(_)` handles the same errors without binding them. `p` MAY be any pattern for a value of `F`: `F(Timeout(_))` handles only Timeout. `F(p)` does not take apart a field, as a constructor pattern does: it tests that the error is a value of `F`, and matches `p` against that value. This is the counterpart of `F(e)`, which leaves the value as it is and gives it the type `F`.
- For removing tags, an arm `F(p)` counts as an arm for each member of `F` with the values that `p` matches. A member in E is removed when the arms without guards handle all its values, as for any error: an arm `F(f)` or `F(_)` without a guard removes every member of `F`, an arm with a guard removes nothing, and nothing is removed from an opaque set variable.
- An arm `F(p)` handles at run time any member error that reaches it, including one inside an opaque set variable (`[dyn.error]`). This is sound because a member error has one type, and the value is a value of `F` whichever member it is.
- W3201: an arm `F(p)` when the original expression can raise none of the members whose values `p` can match (`DbFailure(Timeout(_))` where only Closed can be raised). W3101: an arm `F(p)` when the arms above it cover every value that it matches (`DbFailure(Timeout(ms: 1))` below `Timeout(ms: 1)`), and an arm for a member below an arm `F(f)` without a guard.

#### `?F?` (`option-error-operators`)

`option-error-operators` (`[error.escape]`) names in `expr?T?` the one error `T` that it converts into `Result[A, T]`, and accepts only the name of an error type there (E2106 otherwise). With this proposal the name MAY also be a named error set:

```emel
error Timeout(ms: Int)
error Closed
error QueryFailed(sql: String)
error DbFailure = Timeout | Closed | QueryFailed

# find_user(id: Int) -> User fails DbFailure | NotFound
fn lookup(id: Int) -> Result[User, DbFailure] fails NotFound {
  find_user(id)?DbFailure?
}
```

- `expr?F?` is `Ok(expr) escape { F(f) -> Err(f) }`. It has type `Result[A, F]`, and it removes from E what the arm `F(f)` removes (typing rule 5): every member of `F` that is a concrete tag of E, and nothing from an opaque set variable. At run time it also catches a member that reaches it from an opaque set variable (`[dyn.error]`).
- W3201 is reported as for `?T?`, when E contains no opaque set variable and no member of `F`. A member that E lacks is no reason for a warning: with `fn ping() -> () fails Timeout`, `ping()?DbFailure?` has type `Result[(), DbFailure]` and no warning.
- `Result[A, F]` is not E3202: the second type parameter of `Result` stands for a single error type, which `F` MAY instantiate (typing rule 4). `r!` on it raises the member that the value holds, and adds the members of `F` to E (typing rule 1).
- `?T?` that names a member of `F` is unchanged, because `fails F` is the members of `F`: on `find_user(id)`, `?Timeout?` gives `Result[User, Timeout]` and leaves `Closed | QueryFailed | NotFound` in E.
- `expr?`, which converts `Option.Missing` or `Bool.Unmet`, finds them among the members of a named error set as among the other concrete tags, so E3205 and E3206 count them after a named error set is replaced by its members.
- W3203, which `option-error-operators` reports when the E of a public declaration has `Option.Missing` or `Bool.Unmet`, finds them among the members of a named error set that the fails clause writes in the same way, and points at the name of the named error set.
- These rules belong to `named-error-sets`; `?T?` itself exists only where `option-error-operators` is enabled. A module that enables `option-error-operators` but not `named-error-sets` MAY write `?F?` for a named error set of a dependency, by the rule for Pomes with different settings (above).

#### derive

A named error set `F` MAY derive the traits that a type MAY derive (`[trait.derive]`), with its items in the place of the types of fields:

- **Condition**: every item satisfies the trait, through its own implementation, derived or hand-written, whether the item is an error or a named error set. So `derive Eq` on `error Failure = UserErrors | OrderErrors` needs Eq for `UserErrors` and `OrderErrors`, as a field goes through the implementation for its own type. An item that does not satisfy it is E3302, pointing at the trait name in `derive`, as for a field. Supertraits are not derived implicitly: `derive Ord` needs Eq for `F` (E3302).
- **Show**: the Show of the item the value goes through, without the name of `F`, as the other traits go through the item. When the items that are named error sets derive Show, a value is shown as its member shows it (`NotFound(id: 1)`): the member's own Show already names the error. A hand-written Show of an item is used. Show is the one trait that departs from the enum below: under its rules an error item would be shown with its name twice (`Timeout(Timeout(ms: 1))`), because the name of the variant is the name of the error. A derived Encode writes the name of the item so that Decode can tell which item to read back, and nothing reads back the result of Show.
- **Every other trait**: the rules of derivation for an enum whose variants are the items of `F` in the order written, each with the name of the item and one positional field that holds the value: a value of the error for an error item, and a value of `G` for a named error set item `G`. For `error DbFailure = Transient | QueryFailed`, where `error Transient = Timeout | Closed`, the variants are `Transient(Transient)` and `QueryFailed(QueryFailed)`. The compiler does not declare this enum, and a program cannot refer to it; it could not be declared in the module of its items either, whose names it repeats (E2103). Only its rules of derivation apply, and the variant of a value is the item that its member goes through (above). So:
  - Eq: equal when the values go through the same item and are equal by the Eq of that item.
  - Ord: items in the order written, smaller first; then the Ord of the item.
  - Encode: `Std.Dynamic.variant(name, contents)` with the value, through the Encode of the item, as the one positional item, and Decode reads it back, as for an enum (`[trait.derive]`). A nested named error set nests: `{"tag": "Transient", "value": [{"tag": "Timeout", "value": [{"ms": 1}]}]}`.
  - Shaped: `Std.Shape.visit` with the name of `F` and Variants of the items, each with `PositionalFields` holding the shape of the item.
  - ObjectKey: never derivable (E3311), because every variant has contents.
- `opaque` and `@external` do not apply to a named error set, so E3308 does not arise.
- A hand-written impl for `F` MAY be written in the module of `F` (`[trait.impl]`), and having both it and a derive is E3305. W3301 applies to a named error set that is not `pub` as to a type. Its exception for the derived Show of an error does not apply: what reaches main or a test is a member, not a value of `F`, so a derived Show of `F` is used only where the program uses it.
- `dbg` and `assert` show a value of `F` without Show by showing its member as they would show the member (`[trait.builtin]`), for the reason given for Show, and as an error that reaches main is shown.

The errors of the standard library derive only Show, and a program cannot add impls to them (E3306). A named set of standard library errors can therefore derive Show; Eq, Encode and the others are written by hand with `match` on the members, or come when the standard library adds them to its errors.

#### Display of an error that reaches main or a test

- Unchanged. A named error set adds no tag, so what reaches main is a member error and is shown as it is today (`[dyn.error]`).

### Typing rules

Let `members(F)` be the members of the named error set `F`.

1. In an error set, `F` is `members(F)`.
2. `F(e)` has type `F` when `e : T` and `T ∈ members(F)`, or `T` is a named error set with `members(T) ⊆ members(F)`. The function value `F` has type `fn(T) -> F` under the same condition on `T`, checked once `T` is determined.
3. `fail f` with `f : F` has type `Never`, and adds `members(F)` to E.
4. A type parameter `T` for a single error type MAY be instantiated with `F`; `fails T` then becomes `fails members(F)`.
5. In `expr escape { arms }` with `expr : A fails E`, an arm `F(p)` matches `p` at type `F`, and counts, for each `M ∈ members(F)`, as an arm for `M` that handles the values of `M` that `p` matches. A concrete tag `M` of E is removed when the arms without guards handle all values of `M`, so an arm `F(f)` or `F(_)` without a guard removes `members(F) ∩ E` from the concrete tags of E.
6. In `f match { arms }` with `f : F`, an arm whose pattern is a constructor of `T ∈ members(F)` matches the values of `T`, and an arm `G(p)` with `members(G) ⊆ members(F)` matches the values of `members(G)` that `p` matches at type `G`. The arms are exhaustive when they cover every value of every member.
7. With `option-error-operators`, `expr?F?` with `expr : A fails E` has type `Result[A, F]`, and removes `members(F) ∩ E` from the concrete tags of E, as an arm `F(f)` without a guard does (rule 5).

### Not in this proposal

- **Named error sets in the standard library** (`Std.Json.decode` raises `SyntaxError | DecodeError`): naming a set changes no signature's meaning, because `fails F` is the members of `F`, so it can be added later without breaking programs. Left to a separate proposal.
- **Implicit conversion from a member to `F`**: if it is added later, it could be stated as a bound rather than as subtyping. The requirement on the argument of `F(e)` and of the function value `F` (its type is a member of `F`, checked once it is determined) is a constraint of that kind, which the compiler determines as it determines the built-in traits Immediate and Capability (`[trait.builtin]`). A later proposal could let a position that expects `F` accept a value whose type satisfies it. It would have to account for this: converting a value to `F` changes which implementations and methods apply to it, not the value, so the conversion changes what an expression means. `encode([Timeout(ms: 1)])` writes `[{"ms": 1}]` for a `List[Timeout]` and `[{"tag": "Timeout", "value": [{"ms": 1}]}]` for a `List[DbFailure]`, a derived Ord orders the values by the items of `F` instead of by the Ord of the member, and where a value can be of either type, as an argument whose type is a type parameter bounded by Encode, inference would choose between them.
- **An item qualified by its named error set** (`DbFailure.Timeout(ms: 1)` for `DbFailure(Timeout(ms: 1))`, and `Failure.UserErrors.NotFound(id: 1)` through an item): it would follow variants qualified by the name of their enum (`variant-qualified-by-type`, accepted, not yet implemented: #1018), and is left until they are, together with completion after `F.` in the language server. The items, which give the names, are already decided by this proposal.
- **Giving an item another name**, to choose the name in a derived Encode: left to import aliases, for which `as` is reserved (`[kw.reserved]`), in a separate proposal. The name of an item is the name with which the named error set writes it, so an import alias (`import Users.{NotFound as UserNotFound}`, then `error Failure = UserNotFound | ...`) would give the item that name without a rule of this proposal changing. Errors of the same name from two modules can already be put in one set through items of their own (above). An alias would not change their derived Show, which does not use the names of items: both would still be shown as `NotFound(id: 1)`, as two errors of the same name from two modules are shown today when they reach main (`[dyn.error]`).
- **A pattern that binds a whole member value** at its own type inside a match on `F`: it concerns the patterns of every error, and is left to a separate proposal.

## Diagnostics

- [ ] `E3210`: a named error set that names itself, directly or through other named error sets
- [ ] `E3211`: two items of a named error set with the same name, the same item written twice included
- [ ] `E3212`: the argument of `F(e)` or of the function value `F` has a type that is not a member of `F` or a named error set within `F`
- [ ] `E3213`: a member error whose fields record a capability
- [ ] `E3214`: the type of the argument of `F(e)` or of the function value `F` is not determined within the function
- [ ] `E3215`: two items of a named error set that share a member
- [ ] `W3202`: a `fail` whose operand is a call `F(e)`, when `F` has a member that the type of `e` does not have, which adds every member of `F` where `fail e` adds only the errors of the type of `e`
- [ ] `E2106` (existing): a name after `=` that is neither an error nor a named error set
- [ ] `W3201`, `W3101` (existing): arms `F(p)` in escape, and arms `G(p)` in match
- [ ] `W3201` (existing): `expr?F?` when E contains no opaque set variable and no member of `F`
- [ ] `E2106`, `E3202` (existing): not reported for a named error set in `?T?` and as the second type argument of `Result`
- [ ] `W3203` (existing): `Option.Missing` or `Bool.Unmet` among the members of a named error set in a fails clause, pointing at its name
- [ ] `E3302`, `E3305`, `E3311`, `W3301` (existing): derive for a named error set, with the items in the place of fields

The codes E3204 to E3207 and W3203 are those of `option-error-operators`, and E3208 is used by the open proposal `fallback-operators` (#1052).

## Compatibility

- `error F = ...` does not parse today, so no existing program changes meaning. Without the feature it stays a syntax error.
- `[error.decl]` stated that a type for a value of "either NotFound or DbError" cannot be made, and `[error.escape]` gave that as the reason an arm cannot bind a variable. Both are reworded so that they hold with the feature too: a union of errors is not a type, and a value that can be any of the errors reaching an arm has no type. With the feature, a named error set gives such a value a type, and an arm `F(f)` binds a value of it. An arm that is a bare variable stays a compile error (E3203).
- The error set stays the only place where a union appears (`[data.enum]`): a named error set is a name for an error set.
- No standard library error changes in this proposal.

## Implementation

- Syntax: parse `error F = A | B` and its items, behind the feature.
- Resolution: resolve the items and the members; `F` is a type, a name of an error set, a pattern head in escape and match, and a constructor (called, or as a function value).
- Type checking: expand `F` in error sets; check items and members (cycles, names of items, items that share a member, capabilities); `F(e)` and the function value `F`, with a deferred check of the argument type; `fail f`, with W3202 on `fail F(e)`; escape arms `F(p)`; `match` on `F` by member constructors, with exhaustiveness over members; a named error set in `?T?`, as the arm `F(f)`, and W3203 on its members.
- Run time: a value of `F` is the member error value itself. Every target already gives an error value a descriptor that says which error it is (JS: `$tag` holds the descriptor, `emela-codegen-js/src/emit/errors.rs`; native: the descriptor holds the error's enum id, `emela-codegen-c/src/emit/value.rs`; wasm: the descriptor holds the enum index of an error value, `emela-codegen-wasm/src/emit/mod.rs`), which is what `fail err` of a type parameter relies on. So `F(e)` is the identity, `fail f` raises `f` as it is, an arm `F(p)` tests the descriptor against the members of `F`, and `match` on `F` tests the descriptor as an escape arm does.
- derive: generate the implementations of the enum described above over the member values, without building an enum value at run time: the item a value goes through is found from the descriptor of the member.

## Alternatives

1. **A local enum that wraps each error** (Motivation 1): works today, with an arm per error to wrap and a `match` to unwrap.
2. **A list of `Cause` values** (Motivation 1): works today, but a `Cause` cannot be matched, compared, encoded or decoded, and it also holds defects.
3. **An `error enum` with variants of its own, which is one new tag** (`error enum DbFailure { Timeout(ms: Int), Closed }`): handling one variant would not remove anything from E until every variant is handled, raising a value would not give back the original errors, and a variant that wraps an error needs a name of its own. Naming existing errors keeps every error a tag and makes the wrapping implicit.
4. **Every error as a member of one open `Error` type**, with `e -> ...` binding a value of it in escape: taking a value of it apart needs `match` with `_`, which is never exhaustive, Decode cannot be given to an open type, and raising it would make E "any error".
5. **Built-in generic errors**: `Aggregate[E]` holding `List[E]` for an error or named error set `E`, or `Failed[F]` and `Aggregate[F]` wrapping an ordinary enum. Errors are identified by their tag names (`[error.decl]`), so an escape arm for `Aggregate[A]` could catch an `Aggregate[B]` hidden in an opaque set variable and bind its contents at the wrong type. Making them sound needs a rule for generic errors in general, such as allowing at most one instantiation of a generic error in one error set. A program writes its own `error Aggregate(errors: List[Failure])` in one line instead (Motivation 1).
6. **derive with the member's fields in the place of named contents** (`{"tag": "Timeout", "value": {"ms": 1}}`): shorter output, but `Std.Shape.Contents` cannot hold the shape of a member, which is any Shape (from a hand-written Shaped, or a `Ref`), and a member without fields would encode its value as an empty object where a variant without contents has none. Deriving as for the enum of one positional field per item needs neither a condition on the member's Shaped nor a rule for members without fields.
7. **A member value converted to `F` implicitly**, where `F` is expected (`[Timeout(ms: 1)]` as a `List[DbFailure]`): it adds a coercion to inference, where today only Never is accepted at a position that expects another type (`[type.rules]`), and `F(e)` already makes the value of `F` in a few characters. The coercion would also change which implementations apply to the value without anything written: the derived Encode of `F` writes the name of the item, which the Encode of the member does not. Left out of this proposal (see "Not in this proposal").
8. **`F` only as a called constructor**, with `F` written without a call a compile error: `|e| F(e)` needs the same deferred check of the argument type, so forbidding the function value removes no rule, and `List.map(xs, F)` is the form every other constructor with fields allows (`[fn.decl]`).
9. **A renaming inside the list of items** (`error Failure = Users.NotFound as UserNotFound | Orders.NotFound as OrderNotFound`), or `@tag` on an item: a second way to name an error, only for named error sets. Import aliases name an error once for the whole module, and give an item its name through the rule for the names of items ("Not in this proposal").
10. **Flat members for derive** (derive over the members, with their nested named error sets replaced in place): flat output, but two errors of the same name from two modules could never be members of one set without renaming. Following the items lets a program put such errors in one set through items of their own.
11. **Variants that wrap the members** (`error F { Closed(Closed), Transient(Transient) }`, each variant holding one error or named error set, the tags staying those of the members): the value would remember its variant, the variants could be named freely, derive would be the derive of an ordinary enum, and a match arm `Closed(c)` would bind the member. But a value of `F` would be a wrapper, not the member, so `fail` of a value of a type parameter for a single error type (and `Result[A, F]` of #1034) would have to unwrap it at run time, or such parameters could not take `F`; and a variant with the name of an error of the same module is E2103 today. A named error set keeps `F(e)` the identity.
12. **A member error whose fields record a capability, with the named error set carrying its hidden set**: `F` would get hidden set type parameters of its own, decided when a value is made, and every rule above would have to say how they combine. Such errors are rare, and leaving them out keeps `F` a type without parameters.
13. **An item written twice, or a member reached through two items, given one place** (the first item written, or the last), or rejected only when the named error set derives something: the members are a set, as the errors of `fails` are, so neither changes a member, and the overlap is harmless for `fails`, escape and match. But the items give the structure of the derived implementations, and the place would have to be chosen by a rule of its own, with nothing to choose it by: the first item would be the opposite of `with`, where a later item takes precedence for the same effect (`[effect.with]`), and the last would be the opposite of reading order. With either, a derived Decode would read two forms back to the same value, so Encode and Decode would no longer be one to one. Rejecting only with derive would make a declaration valid or not by its `derive` clause, and would treat an item written twice and a member reached through two items apart, although the reason is the same. A list that gives structure names each entry once elsewhere (the traits of a `derive`, E3305; the effects of a handler, E4012), and two items of a layer that provide the same effect are a compile error (E4102). Allowing either can be added later without breaking programs.
14. **A pattern that names a type to bind a value at it** (`e: F` or `e as F` in an escape arm) instead of `F(p)`: a binding takes the type of what its pattern matches, and an escape arm that matches several errors has no type for that, so the pattern would need a rule of its own for `F` anyway. `F(p)` reuses the grammar of a constructor pattern, nests a pattern for the value inside it (`F(Timeout(_))`), and is the counterpart of `F(e)`.

## Prior art

- **Sum types of error cases** (Rust enums with a conversion for each wrapped error, Swift typed throws with an enum): a failure of several kinds is a value of one closed type. Here the closed type is a name for a set of existing errors, and its cases are those errors rather than new constructors.
- **Polymorphic variants and open unions of exceptions** (OCaml polymorphic variants, effect rows of errors): unions of tags that need no declaration. A named error set is declared, and only declared unions are types.

## Open questions
