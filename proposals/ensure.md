---
title: ensure statements
authors: [somnicattus]
status: draft
issue:
touches: [intro.experimental, grammar.expr, kw.reserved, fn.block, fn.ensure (new), fn.loop, dyn.order, fmt.block, diag.list]
requires: []
related: [loop-expression, match-guard-where, guard-type, future-reserved-words]
---

# ensure statements

## Summary

`ensure c else { B }` and `ensure P = v [where g] else { B }` are statements. When the condition holds (`c` is `True`, or `v` matches `P` and `g` is `True`), the rest of the block runs with the names of `P` bound; otherwise the block ends with the value of `B`. The statement is defined by a rewrite into an if or a match whose body is the rest of the block, so it adds no typing rule and no run-time mechanism. It does not add `return`: the block an ensure statement leaves is always the block it is written in. `ensure` becomes a reserved word. The statement lands as the experimental feature `ensure`.

## Motivation

A check that ends the work early, followed by the main work, is written today as an if or a match whose other branch holds everything after the check. Each check moves the main work one level deeper, and the branch that ends early has the same weight on the page as the main work.

`build` in `std/map.emel` makes two such checks:

```emel
fn build[K, V](pairs: List[(K, V)], count: Int) -> (Map[K, V], List[(K, V)]) {
  if count <= 0 {
    (Empty, pairs)
  } else {
    left_count = (count - 1) / 2
    (left, rest) = build(pairs, left_count)
    rest match {
      [(key, value), ..after] -> {
        (right, remaining) = build(after, count - 1 - left_count)
        (node(key, value, left, right), remaining)
      }
      # `from_sorted` asks for no more pairs than there are.
      [] -> panic("Map: build ran out of pairs")
    }
  }
}
```

With ensure statements, the main work stays at the left edge, one statement per line, and each early end is on the line of its check:

```emel
fn build[K, V](pairs: List[(K, V)], count: Int) -> (Map[K, V], List[(K, V)]) {
  ensure count > 0 else { (Empty, pairs) }
  left_count = (count - 1) / 2
  (left, rest) = build(pairs, left_count)
  ensure [(key, value), ..after] = rest else { panic("Map: build ran out of pairs") }
  (right, remaining) = build(after, count - 1 - left_count)
  (node(key, value, left, right), remaining)
}
```

The shape is common. A count over the sources of core, std, `examples` and `tests` (a heuristic over indentation that finds only an if or a match that is the last statement of its block, with one short branch and one branch of two or more statements) finds 37 places:

| Shape | Places | Examples |
|---|---|---|
| An if whose short branch ends the work, with a value or a failure | 16 | `std/map.emel` (`build`), `std/tcp.emel` (`read_onto`), `core/list.emel`, `std/http/request.emel` |
| A match whose main arm takes the value apart and whose other arm (`_`, `None`, `[]`) ends the work | 14 | `std/dynamic.emel`, `std/json.emel`, `std/instant.emel`, `std/duration.emel` (with a guard) |
| Recursion over an enum, both arms of the same weight (`Empty -> ()` and `Node(..) -> { .. }`) | 7 | `std/map.emel` (`each`, `map_values`) |

The first two shapes are the ones an ensure statement is for. The third stays a match: neither arm is the main work.

### What the current specification allows

- A binding `P = e` followed by the rest `S` of its block has the same meaning as `e match { P -> { S } }`. `[fn.block]` limits the pattern of a binding to patterns that always match (E3108), because there is no arm for a value that does not match. An ensure statement is a binding that supplies that arm.
- A local fn per check, or a helper function, keeps the nesting out of one body but moves the main work away from the check and adds a name.
- `Option.or_fail` and escape end the work early only through an error, which changes the function's E.

## Proposal

The statement lands as the experimental feature `ensure` (`[intro.experimental]`). Every rule below applies only to a Pome or a run that enables it.

### Syntax

```ebnf
stmt       = binding | effect_alias | local_fn | ensure_stmt | expr
ensure_stmt = "ensure" ( pattern "=" expr [ "where" expr ] | expr ) "else" block
```

- `ensure` is a reserved word (`[kw.reserved]`). Written as an identifier, in any position, it is a syntax error, as any reserved word is (E1101 or E1102, by position).
- A statement that starts with `ensure` is an ensure statement. It has the pattern form when a sequence that reads as a pattern follows `ensure` and is immediately followed by `=` or `:`, as a binding is told from an expression (`[grammar.expr]`). Otherwise it has the Bool form. A left side that does not read as a pattern (`ensure a + b = 1 else { B }`) is E1111, as for a binding.
- An if in the condition, the value or the guard takes the `else` that follows its block, as an if always does. `ensure if a { b } else { B }` therefore lacks the `else` of the ensure statement (E1101). An if without `else` there is written in parentheses.
- The `else` and its block are required. Rule 3 of `[lex.continuation]` already continues a line that starts with `else`, so the `else` MAY be written on the next line. A line that starts with `where` does not continue the previous line: a long pattern form is split inside brackets.
- A type annotation on the pattern (`ensure P: T = v`) cannot be written: the `:` is a syntax error (E1101, expected `=`). Allowing it later changes no program that compiles.

### Meaning

The rest of an ensure statement is the sequence of statements after it in the same block. An ensure statement and its rest are the same as the following expression, which then becomes the last statement of the block, where `c`, `P`, `v` and `g` are as written, `B` is the contents of the else block, and `S` is the rest:

| Form | Same as |
|---|---|
| `ensure c else { B }` | `if c { S } else { B }` |
| `ensure P = v else { B }` | `v match { P -> { S } ⏎ _ -> { B } }` |
| `ensure P = v where g else { B }` | `v match { P where g -> { S } ⏎ _ -> { B } }` |

- A block with several ensure statements is rewritten from the last one to the first, which gives nested if and match expressions.
- An ensure statement leaves only the block it is written in. It can be written in any block, for example the body of any function (a fn, a local fn, a fn of an impl or a handler, an init), of a loop expression or of a with, an anonymous function or an arm whose body is a block, the blocks of an if, the else block of another ensure statement, and a block expression. In the outermost block of a function body, ending the block ends the call of the function.
- An ensure statement in the outermost block of the body of a loop expression ends the loop expression with `B`, as the branch `{ acc }` does in `if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }` (`[fn.loop]`), which can be written `ensure to > from else { acc }` followed by the call. It is the same rewrite, not a new way to leave a loop.
- The names bound by `P` are visible in `g` and in the rest. They are not visible in `v` or in `B`. A name of `P` hides the same name from then on, as a binding does (`[fn.block]`).
- The rewrite gives the following rules, as it does for if (`[fn.if]`):
  - The condition `c` is a position with the expected type Bool (`[type.rules]`), so its type is Bool or Never. So is the guard `g` (`[fn.match]`).
  - `B` and the rest are the branches of the same if or match, so both have the type of the block. Either MAY have type Never (`fail`, `panic`). `B` does not give a value to the names of `P`: `ensure Some(x) = opt else { 0 }` ends the block with `0`, and does not bind `x` to `0`.
  - `c` or `v` is evaluated first. In the pattern form, `g` is evaluated only when `v` matches `P`. Only one of the rest and `B` is evaluated (`[dyn.order]`).
  - When the block is in tail position, the last expression of the rest and the last expression of `B` are in tail position (`[fn.loop]`). A call to the name of a loop expression as the last expression of the rest is therefore a call in tail position.
  - The match of the pattern form is exhaustive by its `_` arm. When `P` always matches and there is no guard, the `_` arm is redundant (W3101). With a guard it is not: `ensure n = count(xs) where n > 0 else { B }` binds and checks at once.

### Formatting

- `emela fmt` writes `else` on the line where the condition, or the value and the guard, end, after one space, as it writes `} else {` (`[fmt.block]`). If that line ends with a trailing comment, `else` is placed on the next line. The else block follows the rules of blocks: it stays on one line when it was written on one line and the statement fits in the width.
- A long ensure statement is broken only by the rules of `[fmt.wrap]` inside the condition, the value or the guard, and inside the else block. The formatter does not break before `where` or `else`, or after `=`.

### Typing rules

The rewrite gives all of them (above). No rule is added to `[type.rules]`.

## Diagnostics

- [ ] E1116 (new): an ensure statement written as the last statement of its block (`[fn.ensure]`). It has no rest to run. ``this `ensure` has nothing after it`` with ``= help: write after it the statements that run when the condition holds``.
- [ ] W3101: for the `_` arm of the pattern form without a guard, it points at the `else` and its block, and adds ``= help: the pattern always matches; write it as a binding``.
- [ ] E3108: when the feature is enabled, the help also names the ensure statement: ``= help: use `match` or `ensure ... else` to handle the other cases``.
- [ ] E1101, E1102, E1111: `ensure` written as an identifier, a missing `else` or block after an ensure statement, a `:` after its pattern, and a left side that does not read as a pattern use the existing messages.

## Compatibility

A Pome that does not enable the feature does not change: `ensure` stays an identifier, and an ensure statement written there is a syntax error, as it is today (E1109). In a Pome that enables it, a program that uses `ensure` as an identifier stops compiling, and so does a use of a name `ensure` that a dependency declares (a function, a field, a parameter label), since the name cannot be written. No `.emel` file in the repository (std, core, examples, tests) uses `ensure` as an identifier.

When the feature becomes stable, `ensure` is reserved for every program, which breaks programs that use it as an identifier. That change lands in a minor release (`docs/release.md`), and MAY be announced first with a warning on `ensure` as an identifier, as `future-reserved-words` did for `break` and `continue` (W1001).

## Implementation

- `emela-syntax`: lex `ensure` as a keyword when the feature is enabled, and parse `ensure_stmt` as its own statement node, keeping the spans of `ensure`, the pattern or condition, the guard and the `else` block for diagnostics.
- `emela-resolve`: when a block is lowered (`block_body` in `resolve/lower/exprs.rs`), lower an ensure statement and its rest into an `ExprKind::If` or `ExprKind::Match` whose branch holds the rest as a nested block, keeping the spans of the statement so that diagnostics point at it as written.
- `emela-fmt`: `[fmt.block]`.
- Editors: the tree-sitter grammar and the highlighting of `ensure` as a keyword.

## Alternatives

### `return` or `break`

`return`, `break` and `continue` are reserved (`[kw.future]`) and are not added. A loop expression and an anonymous function are functions, so `return` inside them would raise the question of which function it returns from: the loop expression or anonymous function, or the fn it is written in. An ensure statement leaves the block it is written in, so where it goes is fixed by where it is written. It never crosses a with or an escape, so nothing has to be unwound. Leaving across an anonymous function (a non-local exit) is not part of this proposal.

### A match or an if

A match writes both branches with the same weight and at the same depth. An ensure statement is for a branch where one side is the main work and the other ends early. Two branches that join again are still written with if/else.

### A statement that requires `B` to leave

The else block could be required to have type Never. Emela has no `return` or `break`, so the else block could then only fail or panic. A block could not end early with a value of its own, and `build` above could not end with `(Empty, pairs)`.

### A rule against ensure statements in inner blocks

Inside an arm or the block of an if, an ensure statement ends only that block, and the function goes on. A writer who means to return from the function could be warned. No rule is added: where the value of the inner block is not used, its type is usually `()` (the body of an if without `else` MUST have type `()` or `Never`, `[fn.if]`), so a `B` that is meant as the value of the function is a type error there. A `B` that fails or panics does what its writer means in any block: the failure propagates as it does from any other expression.

### A default value instead of ending the block

`Option.or`, `Option.or_fail` and the operators of `fallback-operators` (`opt ?? d`) give the name a value, or fail, and the work goes on. They do not end the block with a value. `x = opt ?? 0` and `ensure Some(x) = opt else { 0 }` differ: the first goes on with `x` bound to `0`, the second ends the block with `0`. A help that suggests `??` on a type mismatch in `B` can be added once `??` is adopted.

### A contextual keyword

`ensure` could stay an identifier everywhere except at the start of a statement, decided by the token after it. The rule has to keep `ensure = 1`, `ensure.f()`, `ensure(x)` and `ensure |> f` as they are, and reads `ensure (x)`, with whitespace, as an ensure statement, so the meaning of a call depends on whitespace. A reserved word needs no such rule, and the cost, programs that name something `ensure`, is paid only by Pomes that enable the feature until it becomes stable.

### Another word

- `guard` is the name of the condition of an arm (`where`, `[fn.match]`), and would give the word two meanings.
- `assert` is an expression that fails with an `AssertionError`.
- `let ... else` needs `let`, which is reserved (`[kw.future]`) and would read as a binding keyword that Emela does not otherwise have.

## Prior art

- Gleam's `use <- bool.guard(when: c, return: b)` passes the rest of the current block as a callback, and ends the block with `b` when `c` is `True`. It ends only the current block, not the enclosing function: the meaning of the Bool form with the condition negated.
- Rust's `let ... else` and Swift's `guard ... else` have a similar shape, but require the else branch to leave the enclosing scope (`return`, `break`, `continue`, `throw`, or a diverging call), so the else branch has type `!` / `Never`.

## Open questions

## Decision
