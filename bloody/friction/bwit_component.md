# Blood friction: bwit_component (and the decoding/merge part of bwit_parser)

What got in the way while porting `wit-component` 0.261 (and `wit-parser`'s `decoding.rs` and
`Resolve::merge`) with Blood v0.0.19. Each entry has a minimal example and the workaround.

## A trait whose implementations borrow different state has no counterpart

`wit-component`'s `ValtypeEncoder` trait has four implementations; two of them hold
`&mut EncodingState`. Blood fields cannot hold borrows, and a trait method cannot hand back a
borrowed encoder (`fn defined_type(&mut self) -> (u32, ComponentDefinedTypeEncoder<'_>)`).
Workaround: one struct `Enc` with every field any implementation reaches and a `Mode` enum that
says which implementation is running; each trait method is one `match` on the mode.

## Changing a variant's payload in place does not write back

```blood
enum Mode { World { outer: bwasm.ComponentType, .. }, .. }
match e.mode {
    .World { outer, .. } => outer.defined_type(def)   // changes a copy, or is refused
}
```

Workaround: the payloads became plain fields of the struct (`e.outer`, `e.ity`, ...), and
`Mode` is a fieldless `@derive(Copy, Eq)` enum.

## `?? ""` on an `Option<view str>` field keeps the view

```blood
let name = r.types.at_view(id).name ?? ""
e.component.alias_export(instance, name, .Type)   // view_escapes: borrows `r`
```

The same happens with a helper that takes `name: str` and returns a struct holding a clone of
it: the checker assumes the result borrows the parameter. Workaround: `(x ?? "").clone()` into a
`let name: str`, and `move` parameters on the helper (`extern_name(move name, move external_id)`).

## `str.find` fails instead of answering an `Option`

`s.find(":")` raises `NotFound`; most call sites want `Option<u64>` (`if let Some(i) = s.find(..)`
in Rust). Workaround: `pub fn find_opt(s, pat) -> Option<u64> { (try s.find(pat)).ok() }` in
`bwit_parser`.

## `bwasm.ValType` has no `Hash`, so a signature cannot be a map key

`Map<(Vec<ValType>, Vec<ValType>), u32>` (the type interning of the shim and fixup modules) is
refused with "no impl of the required trait for `bwasm.ValType`". Workaround: the key is the
signature as text (`sig_key`).

## `blood check pkg/X` does not check the tests

A `moved_read_param` in a test helper (`CustomSection { name, data }` with `data` a read
parameter) passed `blood check` and was refused only by `blood test`. Workaround: run
`blood test` before committing.

Fixed in Blood 0.0.21: `blood check <package>` refuses a `moved_read_param` in a helper of a test
file.
