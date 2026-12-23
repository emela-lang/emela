# Blood friction: emela/lir (from_core)

What got in the way while porting `crates/emela-lir/src/from_core*` to Blood v0.0.19. Each entry
has a minimal example and the workaround used. Newest last.

## `.clone()` of a returned view is still a view

```blood
pub fn Lower.ty(l: Lower, ty: TypeId) -> view Type from { l } { l.sh.core.ty(ty) }

let t = l.ty(ty).clone()          // `t` still borrows `l`: live_view at the next `mut l` use
let t: Type = l.ty(ty).clone()    // type_mismatch: expected `Type`, found `view Type`
```

`.clone()` on a view clones the reference. Workaround: `l.ty(ty).to_owned()`.

## A function calling itself inside a closure passes `check` and is refused at link

```blood
priv fn constructed(e: Expr, mut out: Set<EnumId>) {
    e.for_each_child { c => constructed(c, mut out) }   // unsupported link: bad_callback
}
```

`blood check` accepts it; `blood test` refuses every test that reaches it. Workaround: the closure
calls a helper that calls the function (`constructed_child`, `may_suspend_child`; `emela/core`'s
`tail.rename_child` is the same trick).

## `match try f() {` does not parse

`match try l.expr(e) { .Ok(v) => .. }` is `syntax_error: expected a newline or ';'`.
Workaround: `match (try l.expr(e)) { .. }`.

## Rust names that are Blood keywords

`fail` (a parameter of the pattern compiler and a saved local), `assert` (`Lower::assert`), `is`
(a local), `test` (locals). Workaround: `fail_to`, `saved_fail`, `assert_`, `is_`, `cond_op`,
`entry`.

## Payloads of an owned enum matched by `move` stay borrowed

```blood
match move pat {                                   // pat: emela.core.Pat, owned
    .List { elems, rest } => keep(.List(elems, rest))   // view_escapes
    other => keep(.P(other))
}
match move rest {                                  // rest: Option<Pat>, owned
    .Some(r) if elems.is_empty() => keep(.P(r))    // view_escapes
    other => ..
}
match move p {                                     // p: Piece, owned
    .Text(t) | .Op(.Const(.String(t))) => text.push(t)
    .Op(o) => ops.push(o)                          // "a value that is kept must be owned"
}
```

Workarounds: a plain `match` and `.clone()` of what is kept (patterns are small); `let .Some(r) =
rest else { .. }` after testing the guard first (it consumes the owned local); and two `match move`
in a row instead of an alternative pattern nested two levels deep.
