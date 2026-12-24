# bcst

A lossless concrete syntax tree for Blood: a builder that records nodes and tokens, and an
immutable tree you navigate by index. The text of the tokens, in order, is the text the tree was
built from, so whitespace and comments stay in the tree.

Kinds are a plain `u16` that you map to your own names. The package knows nothing about any
language.

```blood
const ROOT: u16 = 0
const BIN: u16 = 1
const NAME: u16 = 2
const OP: u16 = 3

let b = bcst.Builder.new()
b.start_node(ROOT)
let cp = b.checkpoint()
b.token(NAME, "a")
b.start_node_at(cp, BIN)   // BIN wraps `a` after the fact
b.token(OP, "+")
b.token(NAME, "b")
b.finish_node()
b.finish_node()
let t = b.finish()

let bin = t.root().children(t)[0]
assert bin.kind(t) == BIN
assert bin.text(t) == "a+b"
```

## Design

There are no hidden reference counts in Blood, so the tree is one arena of elements in preorder
and the handles are indices. `Node`, `Token` and `Element` are `Copy` values that carry no
reference to their tree: every query takes the tree (`n.kind(t)`). A handle means something only
with the tree it came from. Listing queries return a `Vec`; single steps (parent, sibling, first
child) take constant time.

## API

Ranges:

- `TextRange { start: u32, end: u32 }`: `new`, `at(offset, len)`, `empty(offset)`, `up_to(end)`,
  `len`, `is_empty`, `contains` (end excluded), `contains_inclusive`, `contains_range`, `cover`,
  `cover_offset`, `intersect -> Option`, `checked_sub -> Option`, `add`. Shows as `start..end`.
- `size_of_text(text) -> u32`.

Building:

- `Builder.new()`, `b.start_node(kind)`, `b.token(kind, text)`, `b.finish_node()`.
- `b.checkpoint() -> Checkpoint`, `b.start_node_at(checkpoint, kind)`: open a node that wraps what
  was added to the innermost open node since the checkpoint.
- `b.finish() -> Tree`: every node closed, one root.

The tree:

- `t.root() -> Node`, `t.text() -> view str`, `t.len()` (elements), `t.element(id) -> Element`.

Nodes (`n.f(t, ...)`):

- `kind`, `text_range`, `text -> view str`, `element`, `parent -> Option<Node>`, `index` (among the
  parent's children and tokens).
- `children -> Vec<Node>`, `children_with_tokens -> Vec<Element>`, `first_child`, `last_child`,
  `first_child_or_token`, `last_child_or_token`.
- `next_sibling`, `prev_sibling`, `next_sibling_or_token`, `prev_sibling_or_token`,
  `siblings(t, Direction)`, `siblings_with_tokens(t, Direction)` (both start with the node itself).
- `ancestors` (the node first, the root last), `descendants`, `descendants_with_tokens`, `tokens`
  (all preorder, the node first).
- `preorder`, `preorder_with_tokens -> Vec<WalkEvent>` with `WalkEvent.Enter(Element)` and
  `WalkEvent.Leave(Element)`.
- `first_token`, `last_token`: descend into first (last) children. As in rowan, an empty node on
  the way gives `.None`.
- `token_at_offset(t, offset) -> TokenAtOffset` (`.None`, `.Single(Token)`, `.Between(Token, Token)`;
  `left_biased`, `right_biased`, `tokens`). Empty tokens are never returned.
- `covering_element(t, range) -> Element`: the deepest element containing `range`; for an empty
  range where two children meet, the left one.
- `dump(t, name: u16 -> str) -> str`: one element per line, `KIND@start..end` and
  `KIND@start..end "text"`, indented two spaces per level.

Tokens:

- `kind`, `text_range`, `text`, `element`, `parent -> Node`, `parent_ancestors`, `index`,
  `next_sibling_or_token`, `prev_sibling_or_token`, `siblings_with_tokens`.
- `next_token`, `prev_token`: the next (previous) token in text order, defined as in rowan.

Elements: `kind`, `text_range`, `text`, `id`, `parent`, `into_node`, `into_token`,
`next_sibling_or_token`, `prev_sibling_or_token`, `first_token`, `last_token`.

## Tests

```sh
blood test pkg/bcst
```

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License 2.0
(`LICENSE-APACHE`), at your option.

This package is a port of `rowan`; their notices are in `NOTICE.md`.
