# Blood friction: emela/syntax

What got in the way while porting `crates/emela-syntax` to Blood v0.0.19. Newest last.

## A value in tail position of a unit function is a type error

Rust discards a value with `;`. In Blood the last expression of a block is its value, so a unit
function or an `if` without `else` that ends in a call returning a value is refused:

```blood
fn f(mut p: Parser) {
    let m = p.start()
    m.complete(mut p, .Root)   // type_mismatch: the function returns ()
}
```

Workaround: `let _ = m.complete(...)`, or a unit wrapper (`Marker.close`) for the common case.
The grammar has dozens of such tails, so the rewrite was mechanical but noisy.

## Returning a view of a struct's `Vec` field is refused

```blood
pub fn Parse.diagnostics(p: Parse) -> view [Diagnostic] from { p } {
    p.diagnostics.view_of()   // view_escapes, with or without `from { p }`
}
```

Workaround: return `p.diagnostics.clone()`.

## Owned and view strings take different copy methods

A slice of a `str` parameter stored in a `str` local still borrows the parameter and needs
`.clone()`; a `view str` returned by a function refuses `.clone()` into a `str` (it stays a view)
and needs `.to_owned()`, while `.to_owned()` on the slice of a `str` field is refused.

```blood
let a: str = lx.src[pos..end].clone()      // ok; `.to_owned()` is refused here
let b: str = token.text(t).to_owned()      // ok; `.clone()` gives `view str` here
```

Workaround: pick by trial; the checker's hint names the other one.

## No `contains` on slices and fixed arrays

`[T]` and `[T; N]` have no `.contains(x)`, so the Rust `RECOVERY.contains(&kind)` and
`EXTERNAL_LANGUAGES.contains(&name)` became small loops (`kind_in`, `str_in`).

## Match guards cannot call `mut` methods

The parser's lookahead spends fuel, so `p.nth(1)` takes `mut p` and cannot appear in a guard
(`MINUS if matches!(p.nth(1), INT | FLOAT)` in Rust). Workaround: `p.peek(1)` (no fuel) in the
guard.

## A free helper named like the method being defined resolves to the method

Inside `pub fn TypeDecl.name(x: TypeDecl, t: cst.Tree)`, a call `name(x.syntax, t)` meant for a
`priv fn name(node: SyntaxNode, ...)` in the same namespace was checked against the method and
refused (`expected TypeDecl, found SyntaxNode`). Workaround: rename the helper (`first_name`).

## `Option.map` with an inferred binder needs `move`

`k.map { k => k.text(t).to_owned() }` is refused (`closure parameter 1 expects move`); write
`{ move k => ... }`.

## Test dependencies need the capability twice

`test_deps: [Dep { name: "snapshot" }]` fails with "hands 'snapshot' the capability 'Fs' it may
not reach". Workaround: `Dep { name: "snapshot", caps: [.Fs] }` and `test_caps: [.Fs]`.

## Derived `Show` qualifies enum variants

`@derive(Show)` prints `SyntaxKind.LowerName`, not the variant alone, so the Rust `{:?}` names
(`LOWER_NAME`) needed a generated `name()` table and a hand-written `Show`.
