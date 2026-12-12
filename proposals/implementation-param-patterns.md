---
title: Parameters of fns in impls and handlers are patterns
authors: [somnicattus]
status: accepted
issue:
touches: [grammar.decl, fn.decl, fn.block, type.fn, trait.impl, effect.handler, diag.list]
requires: []
related: []
pr: 1030
decided: 2026-12-08
---

# Parameters of fns in impls and handlers are patterns

## Summary

A parameter of an fn in an impl or in a handler is written as a parameter of an anonymous function is: a pattern, optionally followed by a type, which MUST be the type that the declaration gives (`fn insert((key, value), m)`, `fn on_event(_)`, `fn eq(self, other: Self)`). These fns implement a trait fn or an effect operation declared elsewhere, which gives the labels of named arguments, so their parameter names are labels of nothing and the reason that limits parameters to names does not apply. The parameters of declarations (top-level fns, local fns, trait fns, effect operations, handler members, init) stay names.

## Motivation

### The reason for names does not hold for implementations

`[fn.decl]` limits "the parameters of top-level fns, local fns, fns in impls and handlers, and operations of traits and effects" to names, "because a parameter name also serves as the label of a named argument (6.2) and as the link to the declaration".

For an fn in an impl or in a handler, the declaration is somewhere else. The types of the parameters are determined by the declaration (`[trait.impl]`, `[effect.handler]`), and only the number of parameters has to match. The labels of a call are the parameter names of the declaration: `g.greet(times: 2, name: "a")` calls an implementation written `fn greet(who, n)` of the operation `fn greet(name: String, times: Int) -> String`, and `who` receives `"a"`; the same holds for a trait fn called as a method or as `Greet.greet(x, times: 2, name: "a")`. The names in the implementation are never looked up from outside it. They play the part that the parameters of an anonymous function play, and those can be patterns (`[fn.decl]`).

### What a pattern gives

- A parameter that the implementation does not use can be written `_`, instead of a name that suggests it means something.
- A parameter of a tuple or a single-constructor type can be taken apart where it is received (`fn insert((key, value), m)`), without a binding at the start of the body.
- The rule for which parameters are names gets one reason: a parameter is a name exactly when its name is a label.

A search of std, core, the examples, `tests/laws` and the test programs of the compiler found no fn in an impl or a handler that takes a parameter apart at the start of its body. The change is about the rule, not about repetition in existing code.

### Types on parameters of implementations

`[trait.impl]` and `[effect.handler]` say that the parameter types of an implementation are not written. The compiler accepts a type on a parameter of an fn in an impl and checks it against the declaration (`fn same(self, other: Pt)` and `fn same(self, other: Self)` both implement `fn same(self, other: Self) -> Bool` for `Pt`; a different type is E3001). The grammar of fns in handlers has no place for a type. Writing the parameters as those of an anonymous function makes the type optional in both, as it is in an anonymous function, and states the check the compiler already makes for impls.

## Proposal

### Syntax

`[grammar.decl]`:

```ebnf
handler_item = "init" [ "(" [ params ] ")" ] [ block ]
             | "release" block
             | [ "suspend" ] "fn" lower_name "(" [ pat_param { "," pat_param } ] ")" block
             | handler_decl                                      (* inner handler; 8.4 *)

impl_item    = "fn" lower_name "(" [ impl_param { "," impl_param } ] ")" block
impl_param   = "self" | pat_param
pat_param    = pattern [ ":" type ]                              (* 8.4, 10.2 *)
```

`params` and `param` are unchanged. They remain the parameters of fn_decl, local_fn, trait_item, op_sig, member_sig and init.

### Meaning

- `fn f(p1, ..., pn) body` in an impl or a handler means the same as `fn f(t1, ..., tn) { p1 = t1; ...; pn = tn; body }`, with the patterns matched from left to right, as for an anonymous function (`[fn.decl]`).
- The pattern of a parameter MUST always match (E3108). Binding the same name in two parameters is E2109.
- `self` in an impl fn stays the keyword parameter, as today.
- The last parameter of the implementation of a suspend fn, resume, is a pattern as the others. Its type is a function type, so only a name or `_` fits it. `_` means the same as a name the body does not use. A type written on it MUST be the type of resume (`fn(T) -> () fails {} uses {}`, `[effect.handler]`).
- The labels of named arguments, the types of the parameters and the number of parameters stay as they are: given by the declaration in the trait or the effect. The return type is not written, as today.

`[fn.decl]`: the parameters of fns in impls and handlers join those of anonymous functions as the places where a parameter can be a pattern; the rule that a `|` closes the list stays a rule of anonymous functions. The sentence on parameters limited to names lists top-level fns, local fns, and operations of traits and effects, gives as its reason only that a parameter name is the label of a named argument, and gives as the reason for the others that an fn in an impl or a handler is called with the labels of the declaration it implements.

`[fn.block]`: the rule that parameter patterns always match, stated there for anonymous functions, names fns in impls and handlers too.

`[effect.handler]`: the type parameters of a handler are visible in the parameters of its operations as well as in their bodies, since a type can now be written there (`fn set(next: S)` in `handler Memory[S](value: S): State[S]`).

### Typing rules

- Each pattern is checked against the type of the parameter at the same position in the declaration.
- A type written after the pattern MUST be the type that the declaration gives (E3001). In an impl, `Self` and the type parameters of the impl head can be written in it, as today; the type parameters of the trait fn itself cannot.
- In a function type written on such a parameter, an omitted `fails` or `uses` is inferred, as in a type annotation of an anonymous function's parameter (`[type.fn]`), and the declaration determines it. `fn apply(self, f: fn(Int) -> Int)` implements `fn apply(self, f: fn(Int) -> Int) -> Int` of a trait, where the omitted clauses of the declaration are empty; the compiler checks impls this way today.

## Diagnostics

No new diagnostics.

- E3108 (refutable pattern) is extended to the parameters of fns in impls and handlers. Its description in `[diag.list]` names them.
- E2109 covers a name bound in two parameters, as it does for anonymous functions.
- A written type that differs from the declaration's is E3001, as the compiler reports it for impls today.

## Compatibility

Every name is a pattern, and the types the compiler accepts on parameters of fns in impls stay accepted, so every program that compiles now compiles with the same meaning. It is an addition, and it lands as stable in a patch release (`docs/release.md`).

A later feature that gives the names in an implementation a meaning (matching the parameters to the declaration by name, so that their order can differ) would need names in these positions again. No such feature is proposed.

## Implementation

- `emela-syntax`: the parameter lists of impl_item and of the fns in handler_item read a pattern and an optional `: type`, with `self` allowed in an impl_item.
- `emela-resolve`: a pattern parameter is lowered as one of an anonymous function is (`lambda_params` in `resolve/lower.rs`): a hidden parameter and a binding `pattern = parameter` at the head of the body, so the check of bindings reports E3108 and one binder for the list reports E2109.
- `emela-types`: a written parameter type is lowered as a type annotation in a body and unified with the declared type. Impl fns do this today (`infer_fn`); the fns of handlers get the same check.
- No change is expected in code generation, which sees the binding at the head of the body.

## Alternatives

| Alternative | Reason not taken |
|---|---|
| Keep names | A name in these positions is a label of nothing; the reason given for names does not apply |
| Require the names to be those of the declaration | Gives the names a meaning they do not need, and breaks every implementation that renames a parameter |
| Patterns without types | Matches the current text of `[trait.impl]` and `[effect.handler]`, but makes the parameters differ from those of an anonymous function, and makes the compiler reject the types on impl parameters that it accepts and checks today |

## Prior art

None cited. The proposal follows from the rule of `[fn.decl]` itself.

## Open questions

## Decision

`[fn.decl]` limited the parameters of fns in impls and handlers to names because a parameter name is the label of a named argument, but these fns implement a trait fn or an effect operation declared elsewhere, whose parameter names are the labels; the names in the implementation are never looked up from outside it. Their parameters are now written as those of an anonymous function: a pattern that always matches (E3108), optionally followed by a type that MUST be the type the declaration gives (E3001). A parameter is then a name exactly when its name is a label, an unused parameter can be `_`, and the check of written types that the compiler makes for impls is stated and extended to handlers. Every program that compiles now keeps its meaning. Requiring the names of the declaration was rejected because it gives the names a meaning they do not need and breaks implementations that rename a parameter, and patterns without types were rejected because they would make these parameters differ from those of an anonymous function and reject types the compiler accepts today.
