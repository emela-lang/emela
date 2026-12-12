---
title: Variants qualified by the name of their enum
authors: [Allianaab2m]
status: accepted
issue:
touches: [data.enum, module.resolution, diag.list]
requires: []
related: []
pr: 987
decided: 2026-12-04
---

# Variants qualified by the name of their enum

## Summary

A variant can be written qualified by the name of its enum, with `.`: `Kind.Whitespace`, `PatKind.Wild`, `Lexer.Token.Word`. The variants of an enum are scoped under that enum, so two enums of one module MAY have variants with the same name. On the left of `.`, a module comes first: a name is looked up as an enum only when no module of that name is in scope. Every way of writing a variant that compiles now keeps its meaning.

## Motivation

A variant is a name of the module that defines its enum (`[module.resolution]`). It can be written unqualified, after importing it by name, or qualified by the module (`Hir.PWild`). Nothing narrower than the module can qualify it.

In a program with many enums of many variants, this makes the import lists the largest part of a module. Project Graft (an implementation of Emela in Emela) shows the size:

- `check/src/resolve.emel` imports about 305 names, and `check/src/body.emel` about 233. Most of them are variants: the module `Hir` alone has 14 enums with about 110 variants.
- The lexer, the parser, the formatter and the type checker each list the 70 variants of `Token.Kind`, and every new module that uses `Kind` repeats the list.

Qualifying by the module does not help much. `Hir.PWild` in every arm of a match is long, and does not say which enum the variant belongs to.

Because variants share the module's constructor namespace, two enums of one module cannot have variants with the same name (E2103). Programs work around it with prefixes that stand for the enum: `PWild` and `PBind` for patterns, `TPath` and `TFn` for types, `LInt` and `LString` for literals. The prefix is a namespace written by hand, and it is what the qualification by the enum gives.

The current compiler rejects the qualified form (at `2449ba49`):

```emel
enum Kind {
  Whitespace
  Newline
}

fn f(k: Kind) -> Int {
  k match {
    Kind.Whitespace -> 1 # E2106: expected module or trait, found enum `Kind`
    Kind.Newline    -> 2
  }
}
```

## Proposal

### Syntax

No change. A qualified variant has the shape of a `type_ref` (`[ module_path "." ] type_name`), which expressions and patterns already accept (`[grammar.expr]`, `[grammar.pattern]`).

### Meaning

- The variants of an enum are names in the scope of that enum. `E.V` names the variant V of the enum E, in an expression and in a pattern. Only variants are scoped under an enum: a lower name after an enum (`Kind.from_text`) is E2106, as now.
- E is written as a type is written: unqualified when it is in scope (defined in the module, imported by name, or in the Prelude), or qualified by its module (`Lexer.Token.Word`).
- On the left of `.`, a module comes first. A name X on the left is looked up as an enum only when no module named X is in scope, built-in modules included. When a module X is in scope, `X.Y` names the definition Y of that module, whatever Y is, and an enum X in scope is not looked at.

  ```emel
  import Hir.{PatKind}
  import Lexer.{Token}
  import Token

  fn main() {
    p = PatKind.Wild # no module PatKind: the variant Wild of the enum PatKind
    k = Token.Space # the definition Space of the module Token
    t = Lexer.Token.Word # the variant Word of the enum Token of the module Lexer
    ()
  }
  ```

- The enums of the Prelude follow the same rule. `Ordering.Less` names the variant, since there is no module `Ordering`. `Option.Some` and `Bool.True` name definitions of the built-in modules `Option` and `Bool`, which do not exist (E2102, as now); their variants are written unqualified.
- A variant is also a name of its module, as now: unqualified, as `M.V`, and in `import M.{V}`.
- Two enums of one module MAY have variants with the same name. A variant does not collide with a variant of another enum; it still collides with any other constructor of the module (a type with fields, an error, a handler with fields) and with a type of the same name (E2103). Those constructors are not scoped under anything, so allowing the collision would leave them with no way to be written.
- When the name V is a variant of two or more enums of the module M that are visible at that place, the unqualified V and `M.V` are ambiguous (E2114), and `import M.{V}` imports two different definitions with the same name (E2103). Variants that are not pub do not count outside their module. The qualified `E.V` is never ambiguous.
- Variants follow the pub and opaque of their enum, as now. `E.V` for a variant that is not visible is E2104.

### Typing rules

No change. `E.V` has the same type and the same constructor as the variant written unqualified.

## Diagnostics

- [ ] E2106: no longer reported for an enum on the left of `.` followed by a type name. Still reported when a lower name follows.
- [ ] E2102: reported for `E.V` where the enum E has no variant V. For `X.Y` where the module X has no Y and an enum X in scope has a variant Y, a help names the form to write: ``= help: the enum `Token` has a variant `Word`; write `Lexer.Token.Word` ``, or ``= help: write `Some` `` for an enum of the Prelude. The help does not change what `X.Y` resolves to.
- [ ] E2103: no longer reported for variants with the same name in different enums of one module. Reported for `import M.{V}` when V is a variant of two enums of M.
- [ ] E2114 (new): an unqualified variant, or one qualified by its module, whose name is a variant of two or more enums of that module. At the name. The help lists the qualified forms: ``= help: write `Email.Plain` or `Attachment.Plain` ``. Message: ``ambiguous variant `Plain`: a variant of `Email` and `Attachment` ``.

## Compatibility

Every program that compiles now compiles with the same meaning. Everything that can be written on the left of `.` now is a module or a Trait, and a module still comes first; the unqualified form, `M.V` and `import M.{V}` resolve as before. Programs rejected now with E2106 (`Kind.Whitespace`) or E2103 (variants with the same name in two enums) start to compile. The change can land in a minor release without an experimental stage.

## Implementation

- Resolution: a scope of variants per enum, looked up when the left of `.` is a name with no module of that name in scope and that names an enum. The module-level constructor namespace keeps every variant, and records the names that belong to more than one enum, for E2114 and E2103.
- Formatter: no change, the shape is an existing `type_ref`.
- Language server: completion after `E.` lists the variants of E; hover and go to definition on `E.V`.

Out of scope: constants qualified by their module (`Format.DEFAULT_WIDTH`, E1101 now). It changes the grammar (an `upper_name` after `.`) and the value namespace, and is left to its own proposal.

## Alternatives

- `::` as the separator for the scope of a type (`Kind::Whitespace`). It tells by its spelling whether the left side is a module or a type. Rejected: every other name that belongs to something is written with `.` (a module, a Trait, a handler member of an effect such as `Files.Open`), and the handler member is already an upper-case name that belongs to something other than a module. Using `::` only for variants would make the separator depend on what the left side is, and a path through a module would mix both (`Hir.PatKind::Wild`). It also adds a token to the lexer, the formatter and the language server.
- Different separators for modules and for the scope of a type (`Token::Kind.Space`). Rejected: every qualification by a module in existing programs (`List.map`, `Files.Open`) would change, and the collision would remain, since the same spelling `Token` still names both a module and an enum. Telling modules from types needs a different spelling of module names, which is a change of `[module.name]` well beyond this proposal.
- Looking up the enum when the module has no definition Y, or when its Y is ambiguous. It resolves more programs, but `Token.Space` and `Token.Word` could then name things of two different modules, depending only on the name on the right. Rejected for the one-line rule: a module in scope always decides `X.`.
- Looking up the enum first when it has the variant Y (the rule for a module and an effect, `[module.resolution]`). Rejected: it changes the meaning of programs that compile now. With `import Lexer.{Token}` and `import Token`, `Token.Space` names the variant of the module Token today (checked at `2449ba49`).
- An exception for the Prelude, so that `Option.Some` names the variant. Rejected: `Some` can always be written unqualified, so the exception would add a rule without adding a program.
- Allowing a type and a variant with the same name in one module, ambiguous at the use. Rejected: the type's constructor is not scoped under anything, so inside the module it could not be written at all.
- Importing every name of a module (`import Hir.{..}`) or every variant of an enum (`import Token.Kind.{..}`). Rejected: the place a name comes from is no longer written in the module (`[module.import]` states that there is no such notation), and a name added to a dependency can make a dependent fail with E2103.
- Resolving an unqualified variant from the expected type (`k match { Wild -> ... }` with k of type PatKind, without importing Wild). It removes the qualifier too, but name resolution runs before type checking and does not see types. It is left to a separate proposal; this one does not depend on it.
- Aliases for imports (`import Syntax.{LocalFn as LocalFnNode}`). They help when two modules export the same name, but they do not shorten the import lists.

## Prior art

- Rust and Swift scope the variants of an enum under the enum (`Kind::Whitespace`, `Kind.whitespace`). Swift also resolves `.whitespace` from the expected type. Rust uses `::` for modules and types alike; modules and types are told apart by the case of their names.
- Go has no names scoped under a type, and programs prefix constants with the type's name (`KindSpace`). A package name and a top-level name that collide in a file are a compile error.
- MoonBit writes packages with a sigil (`@token.f`) and constructors as `Kind::Space`. An unqualified constructor that belongs to two types is a compile error (E4124), resolved by the type's name or by the expected type.
- OCaml puts constructors in the module scope and disambiguates them by the expected type.
- Haskell puts constructors in the module scope and imports them with their type (`import M (Kind(..))`).

## Open questions

## Decision

Variants were names of their module and could be qualified only by the module, so programs with many enums imported long lists of variants, and prefixed variant names by hand (`PWild`, `TPath`) to avoid E2103 between enums of one module. Scoping the variants under their enum lets them be written `E.V`, with the separator every other qualified name uses, and lets two enums of one module have variants with the same name; the unqualified form is an error (E2114) only where it is ambiguous. A module on the left of `.` always comes first, so every program that compiles now keeps its meaning and one rule decides what `X.` names. Looking up the enum first, or falling back to it when the module has no such name, was rejected: the first changes programs that compile now, and the second lets the name on the right decide what `X` names. `::` was rejected because the separator would depend on what the left side is. Constants qualified by their module, and resolving a variant from the expected type, are left to separate proposals.
