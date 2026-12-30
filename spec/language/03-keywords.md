# 3. Reserved words and attributes `[kw]`

There are 29 reserved words, and none of them can be used as an identifier in any position. In addition, there are words that have meaning only in specific positions, and words reserved for the future.

## 3.1 Reserved words `[kw.reserved]`

| Category | Words |
|---|---|
| Declarations | `fn` `type` `enum` `error` `const` `trait` `impl` `effect` `handler` `layer` `import` |
| Modifiers | `pub` `opaque` `suspend` |
| Expressions | `if` `else` `match` `where` `fail` `escape` `use` `with` `assert` `loop` `for` `break` |
| Special names | `self` `Self` |
| Reserved, not used yet | `as` |

`as` is reserved for import aliases. No syntax uses it yet.

Experimental (`ensure`). `ensure` and `instead` are also reserved words, of the category Expressions. `ensure` starts an ensure statement, and `instead` comes before the block that gives the value of the block in place of its rest (`[fn.ensure]`). Without the feature, they are in `[kw.future]`.

Experimental (`dyn-handler`). `provide` is also a reserved word, of the category Expressions (`[effect.dyn-handler]`). Without the feature, `provide` is an ordinary identifier.

## 3.2 Contextual keywords `[kw.contextual]`

The following words act as keywords only in the positions shown. In any other position they are ordinary identifiers.

| Word | Position |
|---|---|
| `fails` | Function signatures and function types |
| `uses` | Function signatures and function types |
| `derive` | The end of a type, enum, or error declaration, and the body of a trait |
| `init` `release` | The body of a handler (and `release` inside `provide { ... }`, experimental `dyn-handler`, `[effect.dyn-handler]`) |
| `of` | Label declarations (8.9) |
| `by` | with items (8.9), and after the name of an fn in an impl or a handler (10.2, 8.4) |
| `pure` | Before `fn` or `suspend fn` in a top-level fn declaration (`[ext.decl]`) |
| `dyn` | Experimental (`dyn-handler`). Immediately before `handler` in a top-level `dyn handler` declaration, an effect member declaration, or a member implementation (`[effect.dyn-handler]`) |

## 3.3 Reserved for the future `[kw.future]`

The following words have no syntax, but they cannot be used as identifiers either. A word is kept here so that a later version can give it syntax, or a diagnostic that shows how the same thing is written, without breaking programs. A word can be kept here although no syntax for it is planned.

`var` `return` `while` `let` `mut` `in` `do` `try` `catch` `throw` `async` `defer` `macro` `mod` `finally` `continue` `null` `nil` `typeof` `ensure` `instead`

Until 0.30, `finally`, `continue`, `null`, `nil`, `typeof`, `ensure` and `instead` can be used as identifiers, and each such use is reported with the warning W1001 (except in a module that enables the experimental feature `ensure`, where `ensure` and `instead` are reserved words of `[kw.reserved]`). From 0.30 they are reserved as the other words are.

## 3.4 Not keywords `[kw.non-keyword]`

- `True`, `False`, `Some`, and `None` are constructors of enums in the Prelude.
- Experimental (`option-error-operators`). `Ok` and `Err` are constructors of `Result` in the Prelude (`[api.result]`).
- `panic`, `todo`, and `dbg` are functions in the Prelude.
- `Immediate`, `Pure`, `Async`, `Io`, `Eq`, and similar names are the names of built-in Traits and effects.

## 3.5 Attributes `[kw.annotation]`

An attribute has the form `@name(arguments)` and is placed immediately before a declaration. Only attributes built into the compiler can be used. Users cannot define new attributes.

| Attribute | Target | Meaning |
|---|---|---|
| `@external(...)` | fn without a body | Points to an implementation on the host side. It can also be attached to a type without fields (chapter 12) |
| `@export(...)` | Top-level fn with a body | Exposes the fn to the host under a name, for each target (`[ext.export]`). An `@export` fn whose first parameter has a function type is an entry adapter and is not exposed by itself |
| `@entry(...)` | Top-level fn of the entry module | Exposes the fn through an entry adapter (`[ext.entry]`) |
| `@test` | fn | The function is a test function (chapter 13) |
| `@deprecated(...)` | Any declaration | Warns at each use site |
| `@intrinsic` | fn without a body, effect, handler without a body, and type without fields (only at the top level of the bundled sources) | On a fn, the fn is a built-in function implemented by the compiler. The signature is written in Emela syntax, and the implementation is looked up by name in the compiler's table of built-in functions. A fn with this attribute satisfies the `@external` constraints in 17.3. On an effect, the effect becomes a built-in effect (8.1, 11.2, 11.3). On a type without fields, the type is a built-in type whose values the runtime represents (Bytes, `[api.std.bytes]`), looked up by name in the compiler's table of built-in types; it satisfies the `@external` constraint of 17.3 too. On a handler without a body, the handler is a built-in handler whose init, release and operations the runtime implements (`Tasks`, `Queue`, 11.2, 11.9); the fields after its name are the parameters of its init, and an init without a block only declares its parameters. Outside the bundled sources it cannot be used (E2201), and an effect with it is checked as a user effect. Attaching it to a fn with a body or to any other declaration is a compile error (E2202). Attributes cannot be written on a fn inside a trait, impl, or handler (`[grammar.decl]`) |
| `@key("name")` | Fields of types and of named contents of variants | The key of the field in a derived Encode, Decode and Shaped (`[trait.derive]`), instead of the name of the field |
| `@tag("name")` | Variants of enums | The tag of the variant in a derived Encode, Decode and Shaped, instead of the name of the variant |

The argument of `@key` and `@tag` is one string literal. `@key` on anything but a field, `@tag` on anything but a variant, either of them twice on one field or variant, or any other argument is a compile error (E3310). The fields of an error declaration are fields of a type (7.1). Two fields of one type or of one variant with the same key, or two variants of one enum with the same tag, is a compile error (E3309). The attributes have no effect on code that is not derived: a field is still accessed and constructed by its name.

Experimental (`dyn-handler`). `@intrinsic` MAY also be attached to a top-level `dyn handler` without a body in the bundled sources (`[effect.dyn-handler]`).
