# Blood friction: unify

What got in the way while writing `pkg/bunify` on Blood v0.0.19. Newest last.

## `unmarked_copy` flags a generic enum whose payload is a type parameter

```blood
priv enum Undo<V> {
    NewElem
    SetElem { index: u64, value: V }
}
```

`blood lint` reports "`enum` holds only values that copy, and is not declared `@derive(Copy)`",
although `V` is instantiated with `str` and other owning types. Workaround: keep the generic
values on a separate `Vec<V>` stack and make the undo record hold only `Copy` fields.

## `blood-lint.json` is only read at the workspace root

A `blood-lint.json` next to a member's `package.blood` (`pkg/bunify/blood-lint.json`) is ignored;
only the one at the workspace root applies. A package that will become its own repository cannot
carry its lint configuration with it while it lives in a workspace. Workaround: avoid the need for
an exception (see above).
