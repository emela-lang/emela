---
title: Parameters of fns in impls and handlers are patterns
authors: [somnicattus]
status: draft
issue:
touches: [grammar.decl, fn.decl, trait.impl, effect.handler, diag.list]
requires: []
related: []
---

# Parameters of fns in impls and handlers are patterns

## Summary

A parameter of an fn in an impl or in a handler is written as a parameter of an anonymous function is: a pattern, optionally followed by its type (`fn insert((key, value), m)`, `fn on_event(_)`, `fn eq(self, other: Self)`). These fns implement a function declared elsewhere, a trait fn or an effect operation. The declaration gives the types of the parameters and the labels of named arguments, and the arguments reach the implementation by position. A name there is a label of nothing, so the reason that limits parameters to names does not apply to them. A type written on such a parameter MUST be the type that the declaration gives. The parameters of declarations (top-level fns, local fns, trait fns, effect operations, handler members, init) stay names.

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

`[fn.decl]`: the parameters of fns in impls and handlers join those of anonymous functions as the places where a parameter can be a pattern. The sentence on parameters limited to names lists top-level fns, local fns, and operations of traits and effects, and gives as the reason for the others that an fn in an impl or a handler is called with the labels of the declaration it implements.

### Typing rules

- Each pattern is checked against the type of the parameter at the same position in the declaration.
- A type written after the pattern MUST be the type that the declaration gives (E3001). In an impl, `Self` and the type parameters of the impl head can be written in it, as today; the type parameters of the trait fn itself cannot.

## Diagnostics

No new diagnostics.

- E3108 (refutable pattern) is extended to the parameters of fns in impls and handlers. Its description in `[diag.list]` names them.
- E2109 covers a name bound in two parameters, as it does for anonymous functions.
- A written type that differs from the declaration's is E3001, as the compiler reports it for impls today.

## Compatibility

Every name is a pattern, and the types the compiler accepts on parameters of fns in impls stay accepted, so every program that compiles now compiles with the same meaning. It is an addition, and it lands as stable in a patch release (`docs/release.md`).

A later feature that gives the names in an implementation a meaning (matching the parameters to the declaration by name, so that their order can differ) would need names in these positions again. No such feature is proposed.

## Implementation

- Parser: the parameter lists of impl_item and of the fns in handler_item read a pattern and an optional `: type`, with `self` allowed in an impl_item.
- Types: the implementation is checked as an anonymous function whose parameter types come from the declaration; a written type is unified with the declared one, as for impls today. Exhaustiveness of each pattern uses the check of bindings (E3108).
- Code generation: the same lowering as for the pattern parameters of anonymous functions.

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
