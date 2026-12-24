# Blood friction: wit_parser

What got in the way while writing `pkg/bwit_parser` with Blood v0.0.19. Newest last.

## A child namespace does not see its parent's names

```blood
namespace bwit_parser.ast

pub struct Id { pub name: str, pub span: Span }   // unbound_name: Span; did you mean bwit_parser.Span?
```

`bwit_parser.ast` cannot name `bwit_parser.Span` as `Span`, while `bwit_parser` can name
`ast.Id` relative to itself. Workaround: the AST types qualify every parent type
(`bwit_parser.Span`), and the parser lives in `namespace bwit_parser` and names `ast.X`.

## No mutable bindings in patterns

`match mut item { .Type { id, .. } => { id = c.type_id(id) } }` is a syntax error (`mut` is an
ownership keyword). Rust's `Cloner` and `Remap` update ids in place through `&mut` patterns.
Workaround: the functions take a value and return the rebuilt value
(`Cloner.type_def(def) -> TypeDef`, `Remap.update_ty(ty) -> Type`).

## `match try f() { .. }` does not parse

```blood
match try lex_string_literal(s) {   // syntax_error: expected a newline or ';'
    .Ok(v) => v == expected
    .Err(_) => false
}
```

Workaround: bind first, `let r = try f()` and `match r { .. }`.

## A `catch` arm cannot bind a whole error of a multi-variant enum next to another error type

The parser fails with `ParseError` or the lexer's `LexError` (both enums). An arm can match one
variant (`LexError.Wanted { .. } => ..`) or, as the last arm, catch everything left with `e => ..`
when only one type is left, but there is no way to bind "any `LexError`" while `ParseError` is
still possible. Workaround: thin wrappers around every lexer call (`next_token`, `eat`, `expect`,
...) that catch the only possible type with `e => fail ParseError.Lex(e)`, so the parser fails
with `ParseError` alone.

## A failing call in tail position still needs `?`

`fn f() -> T fails { E } { g()? }` is required; writing `g()` as the last expression is
`unhandled_failure` even though the function fails with the same type. Easy to forget when
porting `Ok(g()?)`-free Rust.

## `Map.get_view` hands out `view u64` where a `u64` is wanted

`if m.index.get_view(k) is .Some(i) { .Some(i) }` is a type mismatch (`view u64`). Workaround:
`Map.lookup(k)`, which clones the (copying) value.

## Mutating an arena element takes a closure

`r.types[id].owner = x` has no counterpart; `std.arena.Arena.update_at(id) { mut t => t.owner = x }`
works, with the closure reading what it captures. Code that changes several fields of one element,
or needs a failing call in the middle, reads the element first, computes, then updates.
