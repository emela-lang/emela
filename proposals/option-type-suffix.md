---
title: The suffix ? for Option types
authors: [Alliana]
status: draft
issue:
touches: [grammar.lex, grammar.type, data.option-suffix (new), module.resolution, error.not, error.fail, type.inference, fn.decl, trait.call, task.combinators, task.deferred, task.semaphore, task.queue, lib.layers, target.string, api.option, api.list, api.string, api.int, api.std.array, api.std.bytes, api.std.map, api.std.dynamic, api.std.dynamic.number, api.std.shape, api.std.process, api.std.env, api.std.task, api.std.deferred, api.std.semaphore, api.std.queue, api.std.http, api.std.http.request, api.std.http.response, api.std.tcp, api.std.path, diag.list]
requires: []
related: []
---

# The suffix ? for Option types

## Summary

In a type position, `T?` denotes `Option[T]`. It adds a way of writing a type, not a type: `T?` and `Option[T]` are the same type, and nothing tells them apart.

```emel
fn find(users: List[User], id: Int) -> User? {
  List.find(users, |u| u.id == id)
}

type Profile(name: String, bio: String?)
```

No `?` operator is added to expressions. `[error.not]` keeps "there is no `?` operator".

## Motivation

- `Option[...]` is written 236 times in the standard library (`crates/*/lib`), more than almost any other type constructor.
- In nested type arguments the brackets pile up: `Map[String, List[Option[Int]]]` becomes `Map[String, List[Int?]]`.
- Types that derive Encode and Decode (`[api.std.dynamic.presence]`) list Option fields one after another. In `type TodoPatch(title: Option[String], due: Option[String])`, `Option[...]` stands out more than what the fields mean.

The change is notation only. No type becomes expressible that `Option[T]` cannot express.

`[type.not]` says there is no null. `T?` can be misread as a type that admits null: one that cannot be nested, and into which a value of `T` goes as is. `T?` here is an Option: a value is wrapped with `Some`, and `Option[Int?]` is not `Int?`. `[data.option-suffix]` states this.

## Proposal

### Syntax

```ebnf
type      = type_atom [ "?" ]
          | "fn" "(" [ type { "," type } ] ")" "->" type
            [ "fails" error_set ] [ "uses" effect_set ]
          | "use" effect_item { "+" effect_item }
type_atom = type_ref [ "[" type_arg { "," type_arg } "]" ]
          | upper_name
          | "Self"
          | "(" ")"
          | "(" type ")"
          | "(" type "," type { "," type } ")"
```

- `?` is a new token. It is written only after a type.
- No whitespace, comment or line break is written between `?` and the type before it. `Int ?` gets no diagnostic of its own; it is an ordinary syntax error.
- `?` applies to the `type_atom` immediately before it. `fn() -> Int?` is a function that returns `Int?`. An Option of a function type is written `(fn() -> Int)?`.
- `use Db?` is a compile error (E1115) with a help to write `(use Db)?`. Otherwise `use Db + Log?` would not say which type `?` applies to.
- At most one `?` is written on a type. `Int??`, and `(Int?)?`, are compile errors (E1114) with a help to write `Option[Int?]`.
- `?` cannot follow an item of an error set (`fails E?`): the items of an error set are not types (`error_item` in `[grammar.type]`).
- `?` outside a type (in an expression or a pattern) gets no diagnostic of its own. It is an ordinary syntax error (E1101, E1109 and others).

### Meaning

- `T?` is `Option[T]`. Type checking, inference, the choice of an impl (`impl Option[A: Eq]: Eq` and the others) and the exhaustiveness check treat it as `Option[T]`.
- `?` always denotes the `Option` of core (`core/option.emel`). It is not a name and is not resolved by name (`[module.resolution]`). In a module that defines its own type `Option`, `Option[Int]` is that type and `Int?` is the Option of core. No warning is given for this.
- A value of `T` is not passed as `T?` without `Some`. There is no implicit conversion (`[type.not]`).

### Two forms, one convention

- Both `Option[T]` and `T?` can be written. `emela fmt` keeps the form written.
- An Option that is not nested is written `T?`. The standard library and the examples of the specification follow this.
- A nested Option is written with `Option[...]` outside: `Option[Int?]`.

### Display of types

Diagnostics, hover and `emela doc` follow the display rules of `[type.inference]`, which gain one rule:

- `Option[T]` whose T is not an Option is displayed as `T?`.
- `Option[T]` whose T is an Option is displayed as `Option[...]`, with T displayed by the same rule (`Option[Int?]`).
- A function type or the type of a capability before `?` is enclosed in parentheses (`(fn() -> Int)?`, `(use Db)?`).

The form written in source is not kept. An inferred type has no written form, and the same type would otherwise be displayed in different forms in different places.

The signatures in the tables of `[api.*]` and the other sections are rewritten by the same convention (`map[A, B](opt: A?, f: fn(A) -> B) -> B?`). Where the text is about the type constructor itself (`enum Option[A]`, `impl Option[A: Eq]: Eq`, the lists of types that have an impl, and the example of `[module.resolution]`), `Option[...]` stays.

## Diagnostics

- [x] E1114: more than one `?` on a type (`T??`, `(T?)?`), with a help to write `Option[T?]`
- [x] E1115: `?` after the type of a capability (`use Db?`), with a help to write `(use Db)?`

## Compatibility

Addition only. `?` in a type position is E1005 today, so no program that compiles now changes meaning. `emela fmt` does not rewrite `Option[T]`, so the result of `emela fmt --check` does not change. The `Option[T]` of the standard library that are not nested are rewritten to `T?` in the implementation.

## Implementation

- Lexer: add the token `?`. If `predicate-function-names` (#619) lands first, a `?` right after a `lower_name` is taken by `predicate_name` by longest match, so it does not collide with the `?` of types, which follows a `type_name`, an `upper_name`, `]` or `)`. That proposal says that no standalone `?` token exists; whichever lands second amends that sentence.
- Parser: a `?` at the end of a `type` wraps it in an Option type node. The node points to the Option of core directly, without resolving the name `Option`.
- The display of types in diagnostics, `emela fmt`, the hover and completion of the LSP, and `emela doc`.
- The standard library: rewrite each `Option[T]` that is not nested to `T?`.

## Alternatives

- Do nothing. `Option[T]` is long, but there is only one rule.
- A type alias (`type Opt[A] = Option[A]`, if type aliases are adopted). It saves three characters, and each Pome would pick its own name.
- A prefix `?T`. `List[?Int]` reads well, but `fn() -> ?Int` puts `->` and `?` side by side. The suffix puts the type that is optional first.
- `fmt` rewrites `Option[T]` to `T?`. Rejected by the author: both forms are kept so that the writer chooses, and a nested Option keeps `Option[...]` outside.
- `T?` as a separate type that admits null: it cannot be nested, and a value of `T` converts to it implicitly. This contradicts `[type.not]` (no null, no implicit conversion).

## Prior art

- Swift: `T?` is notation for `Optional<T>` and can be nested (`Int??`). A value of `T` converts to `T?` implicitly.
- Kotlin: `T?` is a type that admits null and cannot be nested.
- C#: `T?` is `Nullable<T>` for value types and a nullability annotation for reference types.
- Gleam, Rust and Haskell write only the equivalent of `Option[T]`.

## Open questions

- `Option[Int]?` is written with `?` outside and `Option[...]` inside, the reverse of the convention. E1114 is decided syntactically and does not resolve the name `Option`, so `Option[Int]?` is allowed as written. Whether to leave it allowed, or to warn when `Option` resolves to the Option of core.

## Decision
