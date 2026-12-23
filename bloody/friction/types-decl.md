# Blood friction: emela/types (decl: lower, signature, builtin)

What got in the way while porting `decl/lower.rs`, `decl/signature.rs`, `decl/builtin.rs` and
the test harness `tests/common/mod.rs` on Blood v0.0.19.

## `?? fallback` on an owned value still borrows the map it came from

`ArenaMap.get` returns an owned `Option<V>` (a clone), but `m.get(k) ?? []` is treated as a view
of `m`:

```blood
let kinds: Vec<Option<SetKind>> = t.sets.get(def) ?? []
t.sets.insert(def, kinds)            // call_aliases: `kinds` borrows `t`

let labels = sigs.default_labels.get(base.def) ?? []
labels.push(def)
sigs.default_labels.insert(base.def, labels)   // live_view: `labels` borrows `sigs`

let parse = emela.syntax.parse(texts.get(id) ?? "")   // view_escapes
```

Workaround: `match m.get_view(k) { .Some(v) => v.to_owned(), .None => [] }`.

## A companion function hides the free function of the same name

Inside `TyTable.classify_fn_sets`, a bare call `classify_fn_sets(program, ...)` resolves to the
companion itself (`type_mismatch: expected TyTable, found Program`), though the namespace has a
free function `classify_fn_sets` with that signature. Workaround: call the free function by its
full path, `emela.types.classify_fn_sets(...)`.

## `view` slices in struct fields

The Rust `Scope<'a>` holds `&'a [DefId]`, `&'a [ParamKind]` and `Option<&'a [(Vec<DefId>, Row)]>`.

```blood
pub struct Scope { pub params: view [u32], pub result: Option<view [(Vec<u32>, u32)]> }
for p in s.params { .. }          // type_mismatch: found `view [u32]`; a `for` walks ...
for i in 0..s.params.len() { .. } // [lower] invalid_bir (rule 33)
```

Workaround: `Scope` owns copies (`Vec`), which are short. A `mut` borrow cannot be stored at
all, so the state the Rust `Omitted` borrows mutably (`&mut FieldCaps`, `&mut Hidden`,
`&mut InferCtx`) is moved into the scope and taken back with `Scope.finish()`.

## An enum payload cannot be changed through a `match` binding

```blood
match s.omitted {
    .Fields(c) => c.next += 1      // cannot_mutate_immutable_borrow: the binding holds a copy
}
```

Workaround: `let o = std.mem.replace(mut s.omitted, .Empty); match move o { .Fields(c) => { ..;
s.omitted = .Fields(c) } }`.

## A function returning a slice cannot return `[]` in one branch

```blood
pub fn effect_params(p: Program, e: DefId) -> [TypeParam] from { p } {
    match p.item(e) {
        .Some(.Effect(x)) => x.type_params.view_of()
        _ => []                    // view_escapes: borrowed view (the empty literal)
    }
}
```

Workaround: return a `Vec` copy (`effect_params`, `handler_type_params`,
`Signatures.handler_effects`, `TyTable.handler_params`).

## Slices lack `contains` and `get_cloned`

`[T]` has neither; `Vec<T>` has both. Workaround: take `Vec<T>` where `contains` is needed, and an
index check (`set_at`) for `get_cloned`.

## Smaller ones

- A `"""` block string drops the newline after the opener and the one before the closing line,
  so the Rust `r#"\nfn f() ..\n"#` is written with an empty line after `"""` and another before
  the closing `"""`.
- A read parameter passed on to a `move` parameter or stored needs `.clone()` (`IMMEDIATE.clone()`
  for a `const str`, `handler.clone()` for an `Option<str>` parameter put into a diagnostic).
