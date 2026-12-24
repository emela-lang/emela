# Blood friction: emela/resolve

What got in the way while porting `crates/emela-resolve` to Blood v0.0.19. Newest last.

## No type alias

```blood
pub type PackageId = u64   // unsupported_type: `type PackageId` needs a rule after `where`
```

Workaround: `u64` with a doc comment where the Rust code says `PackageId`.

## No `i128`

`int_literal_value` returns `Option<i128>` in Rust, and the type checker compares the value with
the ranges of `Int`, `Int64` and `UInt64`. Blood's widest integer is 64 bits. Workaround:
`hir.I128 { hi: i64, lo: u64 }`, whose derived `Ord` (fields in order) is the numeric order, with
the parsing, negation and decimal printing written out (`std.u64.mul_wide` for the carries).

## `view` and owned values take different copy methods, and which one is which is not visible

A field read through a view, or a binding from matching a view, has the owned type and refuses
`.to_owned()`; a value a function returns as `view T` refuses to become owned with `.clone()`
(the copy is "the same borrow"); and `for x in v` binds views, so `out.push(x)` needs `x.clone()`.

```blood
let name = p.defs.at_view(def).name.to_owned()   // dot_call: no method `.to_owned` on `str`
let name = p.defs.at_view(def).name.clone()      // ok
let edges = g.edges.get_view(m)                  // Option<view Vec<ImportEdge>>
.Some(e) => e.clone()                            // type_mismatch: found view, expected Vec
.Some(e) => e.to_owned()                         // ok
```

Workaround: follow the checker's hint at each site. About 60 sites in this package.

## A `str` computed from a borrowed `str` counts as a borrow of it

```blood
let digits = k.text(t).replace("_", "")   // stored in the HIR: view_escapes (`k` borrows `t`)
let effect = bdebug_fmt.trim(after)            // pushed into a field: view_escapes (borrows `after`)
```

`.clone()` on the result fixed the second and not the first. Workaround: own the input first
(`let raw = k.text(t).to_owned(); raw.replace("_", "")`), in a helper (`digits_of`).

## `for` refuses a `view Vec`

```blood
if imports.get_view(id) is .Some(list) {
    for import in list { .. }    // type_mismatch: found `view std.Vec<Import>`
}
```

Workaround: an index loop (`for k in 0..list.len() { let import = list[k] .. }`).

## An `Option<view V>` cannot be built from an element of a `Vec` field

```blood
pub struct ArenaMap<Id, V> { priv slots: Vec<Option<V>> }
pub fn ArenaMap.get_view(m: ArenaMap<Id, V>, id: Id) -> Option<view V> {
    match m.slots[i] {
        .Some(v) => .Some(v)    // view_escapes: borrows local `v`
        .None => .None
    }
}
```

The same body over `std.arena.Arena<Id, Option<V>>` and `at_view` is accepted, so `ArenaMap` is
built on an arena. But then taking a value out fails:

```blood
let old: Option<V> = m.slots.at_view(id).to_owned()
m.slots.set_at(id, .None)     // live_view: `m` is still borrowed by `old`
```

and assigning a captured local from the closure of `update_at` is refused too. `ArenaMap` has no
`remove` for now; resolution does not need it.

## A struct cannot hold a `mut` borrow

The Rust `Lower<'r, 'a> { r: &'r mut Resolver<'a>, .. }` lives for one item. Workaround: `Lower`
takes the resolver by `move` for one item and gives it back (`Lower.new(move r, module)`,
`Lower.finish(move lw)`; the other fields start from their defaults); the syntax tree of the
item's module is passed as a parameter.

## A function and a namespace cannot share a path

`emela.resolve.resolve` cannot be both the Rust crate's function `resolve` and the namespace of
its module `resolve`. Workaround: the module is the namespace `emela.resolve.resolver`, and
`emela.resolve.resolve` is a function that calls it.

Fixed in Blood 0.0.21: `pub fn a.resolve()` and `namespace a.resolve` can both be declared. The
namespace stays `emela.resolve.resolver`.

## Private companion functions are private to their file

`priv fn Binder.new()` in `lower.blood` is not visible from `lower/exprs.blood`, though both are
in `emela.resolve.resolver`. Workaround: `pub` for every companion used across the files of the
lowering, with a note in the README that the namespace is internal.

## Smaller ones

- `test` and `region` are keywords: a local `test` (a module of the test root) and the Rust field
  `region` become `tst` and `r#region`.
- A positional variant pattern cannot end in `..`: `.ModuleOrEffect(_, _, _)`.
- Tuples have no `cmp`, so the Rust `sort_by_key(|d| (file, range))` became a hand-written
  comparison.
- `.None` as one branch of an `if` inside a `match` arm needs an annotated `let`.
- `std.text.lower` is Unicode's simple case mapping; Rust's `to_lowercase` is the full one (`İ`).
  Only the key that finds files differing in case uses it.
- `blood lint` advised removing the `.clone()` in `ModuleName.single(name.clone())` (`name` bound
  from a view); without it `check` refuses the function (`view_escapes`). Written
  `ModuleName.new([name.clone()])`, which both accept.
- `blood test` stops a test after 30 s; the oracle comparison runs `--release --timeout 3600`.

## A view taken with `?` cannot be read again inside a loop

```blood
pub fn R.find(r: R, k: u64, x: u64) -> Option<u64> {
    let list = r.m.get_view(k)?          // Option<view Vec<u64>>
    for i in 0..list.len() {
        if list[i] == x {
            return .Some(list[i])        // UseUninit: reading from an already-moved slot
        }
    }
    .None
}
```

The same body with `let .Some(list) = r.m.get_view(k) else { return .None }` is accepted.
Workaround: that form in `Resolver.variant` and `Resolver.member`; the other `let .Some(x) = ..
else { return .None }` of the package are `?` (refactoring pass).
