# Blood friction: pretty

What got in the way while writing `pkg/bpretty` on Blood v0.0.19. Newest last.

## Closures cannot be stored, so `column` and `nesting` need a trait

The Rust crate stores `Fn(usize) -> Doc` closures inside the document. Blood closures are
second-class, so a document node cannot hold one. Workaround: the arena is generic over a caller
type `T: bpretty.Thunk`, a `column`/`nesting` node holds a `T`, and the renderer calls
`Thunk.force(t, mut arena, value)`. Callers turn each closure into an enum variant carrying what
it captured.

## No shared ownership for document trees

`RcDoc` shares sub-documents through `Rc`; cloning a Blood enum tree copies it, and a formatter
that builds two alternative layouts over the same pieces would copy exponentially. Workaround:
documents are nodes in an arena named by `Copy` handles.

## A test title is a definition name in its namespace

```blood
priv fn block(mut a: Arena<Static>) -> Doc { .. }
test "block" { .. }
```

is refused with `duplicate_definition: pretty.block`. Ported Rust tests keep their function names
as titles, so a helper with the same name as a test has to be renamed (`block_doc`).

## Splitting a slice of a loop element is refused

```blood
for li in 0..lines.len() {
    let line = lines[li].clone()
    let toks = line[4..].split(" ")   // view_escapes
    use(toks)
}
```

`line[4..].split(" ")` is refused with `view_escapes` ("the view borrows local `line` past its
scope") even though `toks` does not outlive `line`. `line.split(" ")` is accepted. Workaround:
split the whole line and skip the first token.
