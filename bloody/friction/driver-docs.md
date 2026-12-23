# Blood friction: driver (fmt, new, doc)

What got in the way while porting `command/fmt.rs`, `command/new.rs` and `command/doc*.rs` of
`crates/emela-driver`. Each entry has a minimal example and the workaround used.

## A closure type cannot name a failure

```blood
pub fn fmt_write(paths: [str], write: (str, str) -> () fails { IoError }) -> FmtReport
// syntax_error: a closure type forwards `fails E`
```

The Rust `WriteFile` is `&mut dyn FnMut(&Path, &str) -> io::Result<()>`. A closure type can only
forward a type parameter (`fails E`), and then the caller cannot catch `IoError` in particular.
Workaround: the closure returns `Result<(), IoError>`, as the Rust closure does. The Rust
`Option<WriteFile>` became two functions (`fmt_write`, `fmt_check`), since a closure cannot sit
in an `Option` either.

## A field of a read parameter cannot be bound to a local

```blood
pub fn layer_text(program: TypedProgram, def: DefId) -> Option<str> {
    let types = program.types     // not_copyable: `.clone()` on a type parameter needs std.Clone
```

Workaround: write `program.types.…` and `program.hir.…` in full at every use.

## `??` on an element of `Vec<Option<str>>` fails in lowering

```blood
"${sig.labels[i] ?? "_"}"   // [lower] unsupported ownership: BorrowedDef
```

Workaround: a helper `hover_label(labels, i)` with `if i < labels.len() && labels[i] is .Some(l)`.
`[T]` has no `get_view` (only `Vec` does), so the helper indexes after a length check.

## The checker and the linter disagree on a clone of a loop element

```blood
if program.types.sigs.layer_params(def) is .Some(p) {
    for name in p.cap_names {
        cap_names.push(emela.types.TyParam.set(name))           // view_escapes
        cap_names.push(emela.types.TyParam.set(name.clone()))   // checks; lint needless_clone
    }
}
```

Workaround: an index loop, `TyParam.set(p.cap_names[i])`, which both accept.

## A `Box` payload needs `.view()` for its fields

`let .Fn(f) = sig.scheme.ty` binds a `Box<FnTy>`; `f.params` is `unknown_field: no params field on
std.Box`. Workaround: `f.view().params`.

## `blood pkg lock` keeps a pipe open

`blood pkg lock 2>&1 | tail -3` printed its result and then never returned (a process it starts
keeps the pipe). Workaround: redirect to a file, `blood pkg lock > lock.log 2>&1 < /dev/null`.

## `md`'s events lose two things `pulldown-cmark` keeps

- `Block.Code` is the same for an indented block and a fence without an info string. The Rust
  `emela doc` highlights indented code but not a bare fence. Workaround (`pkg/cmark`): look at the
  block's source (`Batch.sources[i]`): a fence starts with at most three spaces and three
  backticks or tildes.
- `md` ends the last line of the input with a newline. `pulldown-cmark` does not, so a code block
  at the end of a doc comment (`##     find(1)` as the last line) has no final newline in its
  text. Workaround (`pkg/cmark`): when the block's text maps (`Batch.source_span`) to the end of
  an input that has no final newline, drop the last newline.
- The HTML `md` writes in `.CommonMark` mode escapes `"` in text as `&quot;`, which
  `pulldown-cmark` does not, so `md.to_html_with` could not be used as it is. `pkg/cmark` writes
  the HTML itself from the events.
