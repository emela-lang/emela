# Blood friction: emela/types

What got in the way while porting `crates/emela-types` to Blood v0.0.19 The first sections are
the foundation (`ty`, `infer`, `scopes`, `sparse`, `diagnostic`, and joining the parts); the parts
ported in parallel follow, each under `## Part: ...`. Newest last within each part.

## A closure that calls its enclosing free function is refused at link time

```blood
pub fn substitute(ty: Ty, tys: [Ty], rows: [Row]) -> Ty {
    match ty {
        ...
        _ => ty.map_children { child => substitute(child, tys, rows) }
    }
}
// refused: [solve] unsupported link: bad_callback (emela.types.substitute)
```

The same shape in a companion of a `mut` context (`t.map_children { child => c.resolve(child) }`
in `InferCtx.resolve`) links and runs. Passing a callback parameter on inside another closure
(`t.for_each_child { c => visit(c, f) }`) is refused the same way, while passing it on directly
(`visit(c, f)` in a `for` loop) works. Workaround: `Ty.children()` (a copy of the immediate
children, in the order `map_children` visits them) and `Ty.with_children(kids)`, and plain loops
in the recursive free functions (`substitute`, `replace_vars`, `collect_row_vars`).

## `for` refuses a `view Vec` returned by a function

`pub fn Row.elems(r: Row) -> view Vec<RowElem> from { r }` cannot be walked with `for`.
Workaround: return a slice, `-> [RowElem] from { r }` with `r.elems.view_of()`; the same for
`InferCtx.subsets()` and `InferCtx.errors()`.

## `ArenaMap.get` through a read parameter is a move

```blood
pub fn TyCons.tag_name(c: TyCons, def: DefId) -> Option<str> {
    c.tags.get(def)   // moved_read_param: cannot move out of read parameter `c`
}
```

`emela.resolve.ArenaMap.get` returns an owned copy, but the checker sees the result as moved out
of `c`. Workaround: `match c.tags.get_view(def) { .Some(n) => .Some(n.to_owned()) .None => .None }`.

## `match try f() { .. }` does not parse

The scrutinee needs parentheses: `match (try c.unify_inner(e, a, v)) { .Ok(_) => .. }`.

## No derived `Debug`

The tests print diagnostics with Rust's `{:?}` (`CapabilityLeak { cap: "x", from: With,
made_at: Some(Span { module: Idx::<ModuleData>(0), range: 709..715 }) }`). `@derive(Show)`
qualifies variants and has no field names in Rust's form, so every type has a hand-written
`debug` (`debug.blood`); the 120 variants of `DiagnosticKind` were generated from the Rust enum
with a throwaway script.

## A field of a borrowed struct passed to `move`

`c.add_subset_of(b.kind, b.sub, b.sup, origin)` with `b` bound by `for b in std.mem.take(mut
c.row_buffer)`: the loop binder is a view, so `b.sub` needs `.clone()` (or `for b in move ..`).
The same for a `const str` pushed into a `Vec<str>` (`IMMEDIATE.clone()`).

## Moving a struct that holds views into a consuming function is refused once the body is big

`BodyInfer` holds `view` fields of the program, the type table and the signatures.
`BodyInfer.finish(move s: BodyInfer) -> BodyTypes` builds owned tables from `s`, and the caller
`check_program_with` was refused: `cannot move out of infer because it borrows read parameter
program; its value is moved into an owned result here`. `-> BodyTypes from {}` did not help, and
a small example of the same shape (a struct with a `view` field, `finish(move i) -> Owned`) is
accepted. Workaround: `finish(mut s: BodyInfer)`, taking each table out with `std.mem.replace`.

## Withheld until fixed

An ownership-checker issue found here was reported privately to the Blood maintainers. The details
will be added once it is fixed and public.

## Part: emela/types (exhaustiveness, scc)

What got in the way while porting `exhaustiveness.rs` and `check/scc.rs` on Blood v0.0.19.

### An array literal in a `let` is a fixed array, not a `Vec`

```blood
priv fn missing(ty: T, arms: Vec<Arm>) -> Vec<str> { .. }

let arms = [arm(circle(w())), arm(empty())]
assert missing(T.Shape, arms) == ["Rect(_, _)"]   // type_mismatch: expected `std.Vec<Arm>`, found `[Arm; 2]`
```

The same literal passed directly as the argument is a `Vec`. Workaround: the test helpers take
`[Arm]`, which both a fixed array and a `Vec` lend.

### No `i128`

`Lit::Int(i128)` holds every integer literal of a pattern. Workaround: reuse
`emela.resolve.hir.I128` (see `friction/resolve.md`), which already has the `Show` that Rust's
`{n}` prints.

### No `Vec.split_off`

`wrap` splits a witness row into the constructor's fields and the rest with
`ws.split_off(arity)`. Workaround: move the items into two vectors in a loop.

## Part: emela/types (decl: lower, signature, builtin)

What got in the way while porting `decl/lower.rs`, `decl/signature.rs`, `decl/builtin.rs` and
the test harness `tests/common/mod.rs` on Blood v0.0.19.

### `?? fallback` on an owned value still borrows the map it came from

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

### A companion function hides the free function of the same name

Inside `TyTable.classify_fn_sets`, a bare call `classify_fn_sets(program, ...)` resolves to the
companion itself (`type_mismatch: expected TyTable, found Program`), though the namespace has a
free function `classify_fn_sets` with that signature. Workaround: call the free function by its
full path, `emela.types.classify_fn_sets(...)`.

### `view` slices in struct fields

The Rust `Scope<'a>` holds `&'a [DefId]`, `&'a [ParamKind]` and `Option<&'a [(Vec<DefId>, Row)]>`.

```blood
pub struct Scope { pub params: view [u32], pub result: Option<view [(Vec<u32>, u32)]> }
for p in s.params { .. }          // type_mismatch: found `view [u32]`; a `for` walks ...
for i in 0..s.params.len() { .. } // [lower] invalid_bir (rule 33)
```

Workaround: `Scope` owns copies (`Vec`), which are short. A `mut` borrow cannot be stored at
all, so the state the Rust `Omitted` borrows mutably (`&mut FieldCaps`, `&mut Hidden`,
`&mut InferCtx`) is moved into the scope and taken back with `Scope.finish()`.

### An enum payload cannot be changed through a `match` binding

```blood
match s.omitted {
    .Fields(c) => c.next += 1      // cannot_mutate_immutable_borrow: the binding holds a copy
}
```

Workaround: `let o = std.mem.replace(mut s.omitted, .Empty); match move o { .Fields(c) => { ..;
s.omitted = .Fields(c) } }`.

### A function returning a slice cannot return `[]` in one branch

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

### Slices lack `contains` and `get_cloned`

`[T]` has neither; `Vec<T>` has both. Workaround: take `Vec<T>` where `contains` is needed, and an
index check (`set_at`) for `get_cloned`.

### Smaller ones

- A `"""` block string drops the newline after the opener and the one before the closing line,
  so the Rust `r#"\nfn f() ..\n"#` is written with an empty line after `"""` and another before
  the closing `"""`.
- A read parameter passed on to a `move` parameter or stored needs `.clone()` (`IMMEDIATE.clone()`
  for a `const str`, `handler.clone()` for an `Option<str>` parameter put into a diagnostic).

## Part: emela/types (decl/traits, decl/methods)

What got in the way while porting `decl/traits.rs` and `decl/methods.rs` on Blood v0.0.19.

### No `RefCell` for a non-`Copy` value

`Traits::satisfies(&self, ..)` records the derived impls it went through in a
`RefCell<FxHashSet<(DefId, DefId)>>`, and `check_derives` sets `exempt: Cell<Option<DefId>>`
through `&Traits`. Blood has `std.cell.Cell<T>` only for `T: Copy + Storable`, and
`@interior_mut` is closed to application code. Taking `mut t: Traits` instead would not reach
the callers either: type inference holds `Traits` in a struct, which can keep a `view` but not a
`mut` borrow.

Workaround: the set of derived impls is fixed once `collect` returns, so each one gets its own
`std.cell.Cell<bool>` when it is registered (`used: Map<ImplKey, std.cell.Cell<bool>>`), and
`satisfies` sets it through `get_view`. `exempt` is a `std.cell.Cell<Option<DefId>>`.

### A fixed array has no `.contains`, nor does `[str]`

```blood
priv const AUTO_TRAITS: [str; 2] = ["Immediate", "Capability"]
AUTO_TRAITS.contains(name)        // dot_call: no method `.contains` on `[str; 2]`
AUTO_TRAITS[..].contains(name)    // dot_call: no method `.contains` on `[str]`
```

Workaround: a `names_contain(names: [str], name: str)` loop.

### An empty slice cannot be lent as `view [T] from { t }`

```blood
pub fn Traits.supertraits(t: Traits, d: DefId) -> [DefId] from { t } {
    let .Some(supers) = t.supers.get_view(d) else {
        return []            // view_escapes; so is `return NO_DEFS[..]` with a `const`
    }
    supers.view_of()
}
```

Workaround: `Traits` keeps an always-empty `no_supers: Vec<DefId>` to lend.

### `[T]` has no `get_view`

`env.get(i)` on `&[TyParam]` becomes `if i < env.len() { env[i] .. }`.

### `.view().clone()` of a `Box<Ty>` is still a view

`.List(elem) => [elem.view().clone()]` is `type_mismatch: expected Ty, found view Ty`. `elem.get()`
(a copy) works.

### Small ones

- `.Cap(..)` is refused (`a positional pattern names every field`): write `.Cap(_, _)`.
- Tuples have no `cmp`, so a sort by `(ty_def, span start)` needs a comparison function.
- `.Some(x) == other` has no expected type for the leading dot: write `Option<DefId>.Some(x)`.
- A `const` such as `INT` passed to a `move` parameter (`Ty.list(INT)`) needs `.clone()`.

## Part: emela/types (decl/layer)

What got in the way while porting `decl/layer.rs` on Blood v0.0.19.

### `.clone()` of a view is the same view

```blood
priv fn Insts.member(i: Insts, origin: u64) -> Option<OpenedMember> {
    let .Some(m) = i.members.get_view(origin) else {
        return .None
    }
    m.clone()   // type_mismatch: expected `Option<OpenedMember>`, found `view Option<OpenedMember>`
}
```

The checker says so ("a view's `.clone()` is the same borrow"). Workaround: `m.to_owned()`. Every
lookup that the Rust code answers with `&T` and that has to return an owned value here needs it.

### A match guard refused inside `check_layers`

```blood
for elem in deps[k].elems() {
    match elem {
        .Tag(t) if met_inside(e.own, provided, t) => {}
        _ => uses.insert(elem.clone())
    }
}
```

`[check] unsupported construct: guard`. The same shape in a small function (a guard calling a
helper on a `Tag` payload of `Row.elems()`, an empty arm, a fallback arm inserting the element)
checks, so the trigger is something else in the large function (`e` is `entries[k]`, `provided`
is a local `Vec<Tag>`); not narrowed down. Workaround: compute the condition with a `match` into a
`bool` and use `if`.

### A leading-dot variant in the first arm of an unannotated `match`

```blood
let owner = match item.supplier_label() {
    .Some(l) => .Some(l)   // dot_call: `.Some` has no expected type here
    .None => program.defs.at_view(member).parent
}
```

The later arm's type is not used for the first. Workaround: `Option<emela.resolve.hir.DefId>.Some(l)`
(or annotate the `let`).

### No nested functions; callbacks through recursion

The Rust `flatten_items` has a nested recursive `go` that passes its two `impl Fn` callbacks down.
Blood has no nested `fn`, and a callback parameter forwarded to a recursive call is the kind of
thing the closure rules make awkward. Since the recursion follows layer nesting (unbounded, and
no guaranteed tail calls), the walk became an explicit stack anyway (`FlatVisit`), and the
callbacks are only called in one place.

## Part: emela/types (check, check/*)

What got in the way while porting `check.rs` and `check/{program_types,export,entry_main,
public_absence,unused_type_params,const_cycle}.rs` on Blood v0.0.19.

### A slice has no `.contains`

```blood
priv fn shortest_cycle(start: DefId, group: [DefId], ..) {
    if group.contains(next) { .. }   // dot_call: no method `.contains` on `[DefId]`
}
```

`Vec.contains` exists, `[T]` does not have it. Workaround: take `Vec<DefId>` (the caller has one).

### `Map.get_view` of a `Vec` value cannot be walked directly

```blood
let .Some(nexts) = edges.get_view(def) else { continue }
for next in nexts {}   // type_mismatch: found `view std.Vec<DefId>`; a `for` walks an array, ...
```

Workaround: `for next in nexts.view_of() {}`.

### `test` cannot name a binding

`for test in options.tests` is a syntax error (`test` is a keyword; `r#test` would do). Renamed
the binding.

### Moving one field out of an owned struct, then the struct

```blood
let body = infer.finish()
for (def, sig) in move body.inferred { .. }
absorb(mut types, move body)   // use_after_move: field `inferred` of `body` was moved
```

Workaround: `let inferred = std.mem.replace(mut body.inferred, [])`, then move `body` whole.
(A function that takes `move body` may move every field out, as `absorb` does.)

### `??` cannot fall back to another `Option`

Rust's `annotation.or(program.defs[main].span)` has no direct spelling: `a ?? b` wants `b: T`.
Workaround: start from the fallback and overwrite it under `if .. is .Some(x)`.

### `emela.resolve.ArenaMap` has no `extend` or iteration of pairs

`types.exprs.extend(body.exprs.iter().map(..))` becomes a loop over `SparseMap.ids()` with
`get` + `insert` (`extend_sparse`, `extend_pairs` in `check.blood`). A companion function
cannot be added to `ArenaMap` from this package, so the helpers are free functions here.

## Part: emela/types (body, coverage)

What got in the way while porting `body.rs`, the skeleton of `body/*.rs` and
`exhaustiveness/coverage.rs` on Blood v0.0.19.

### A view read through a `view` field borrows the whole struct

```blood
pub struct Infer { pub program: view Prog, pub out: Vec<u64> }

pub fn Infer.infer(mut s: Infer, i: u64) -> u64 {
    match s.program.expr(i).kind {
        .Block(xs) => {
            for x in xs {
                t += s.infer(x)   // LenderKilled: lender was overwritten or dropped while a loan was live
            }
        }
        ..
    }
}
```

`xs` points into the program, not into `s`, but the checker counts it as a loan of `s`, so it
cannot stay live across a call that takes `mut s`. Copying the view first
(`let program = s.program`, also with `: view Prog`) does not help. Workaround: copy or clone
the payload before the call (`let xs = xs.clone()`); matching on the view itself is fine as long
as nothing from it is used after the first `mut s` call. `BodyInfer` does this for every HIR
payload it recurses into (blocks, arms, arguments, `with` items).

### Copying `view` fields into another struct borrows the whole struct

```blood
let shapes = Shapes { program: s.program, ty_table: s.ty_table, sigs: s.sigs, unsigned_int }
let ty = s.ctx.resolve(ty)      // LenderKilled
s.diags.push(d)                 // LenderKilled
```

A sub-view read from one field (`let e = s.program.expr(0)`) survives a `mut` borrow of another
field (`s.ctx.bump(..)`), but a struct literal built from the `view` fields keeps all of `s`.
Workaround (`BodyInfer.check_coverage`): resolve every type first, build `Shapes`, collect the
diagnostics in a local `Vec`, then `s.diags.append_move(diags)` after its last use.

### A view into an owned field does not survive a `mut` borrow of another field

```blood
if s.item_insts.get_view(expr) is .Some(insts) {
    for inst in insts.view_of() {
        args.push(resolve_tys(mut s.ctx, inst.args))   // LenderKilled
    }
}
```

The same shape over a `view` field (`s.program.expr(e)` then `s.ctx.push_hint(..)`) is
accepted. Workaround (`BodyInfer.finish`, which owns `s`): take the field out first with
`std.mem.replace(mut s.item_insts, SparseMap.new())`.

### A `mut` receiver is borrowed before its arguments are read

```blood
s.ctx.push_hint(s.program.expr(expr).span)   // LenderKilled
```

Workaround: read the argument into a local first (`let span = s.program.expr(expr).span`).

### No `mut` borrow in a struct, so an owned context is moved in and out

`decl/lower.rs` has `Omitted::Fresh(&'a mut InferCtx)` inside `Scope`. Holding the context by
value means `std.mem.replace(mut s.ctx, InferCtx.new())` to lend it and, after lowering,
`std.mem.replace(mut scope.omitted, Omitted.Empty)` plus `match move` to get it back
(`BodyInfer.lower_type`, `BodyInfer.restore_ctx`): `match` copies the payload, so the context
cannot be taken out of `scope.omitted` in place, and a `mut` parameter cannot be left moved-out.

### No `unreachable!` of any type

The stubs of `body/` need a value of types without one at hand (`Insts`, `Dot`, `Assigned<T>`).
Workaround: `body_port_stub<T>() -> T`, which asserts false and then calls itself, so it
type-checks for every `T` and never returns.

### Smaller ones

- `.clone()` of a `view T` is still a view; an owned copy is `.to_owned()` (`expected.to_owned()`
  for an `Option<view Ty>` parameter). Already in `friction/resolve.md`.
- A `const` (`BOOL`) passed to a `move` parameter needs `.clone()`. Already in
  `friction/lsp.md` for `const str`.
- `for x in v` refuses a `view Vec`, but `for x in v.view_of()` is accepted on one.

## Part: emela/types (body/errors)

What got in the way while porting `body/errors.rs` (error sets, solving the set variables,
leaks) on Blood v0.0.19.

### A closure capturing `s` refused where a loop is accepted

```blood
// In BodyInfer.check_with_values, `entries` from `with_entries(s.program, ..)`, `handlers` a
// clone of a payload of `s.program.expr(with).kind`.
for e in entries {
    if e.named {
        provides.push(e.effect.map_args { a => s.ctx.resolve(a) })   // LenderKilled
    }
}
```

Copying the tags into a local `Vec<Tag>` first and mapping those is refused the same way. The
same closure shape (`tag.map_args { a => s.infer_written_caps(a) }`) is accepted in
`BodyInfer.infer_use`; not narrowed down further. Workaround: an explicit loop over `e.effect.args`
that pushes `s.ctx.resolve(a)`, then `Tag.with_args(e.effect.def, args)`.

### `bfxhash.FxMap` changes values only through a closure

The Rust `solve_round` grows `solution: FxHashMap<RowVar, Row>` with
`solution.entry(v).or_default().insert(a)` inside a loop that also reads `solution.get(w)` and
writes `self.cap_provenance`. `FxMap` has `upsert(k, default) { mut v => .. }` but no view or
`get_mut`, so each test-and-insert would be a closure call plus a cloned lookup. Workaround
(`ErrorsSolution`): solve in a `Map<RowVar, u64>` index plus `Vec<Row>`, remembering the order
in which the set variables entered, and build the `FxMap` at the end by inserting them in that
order. hashbrown places an entry by its hash and the sequence of insertions of absent keys (both
`insert` and `entry` reserve one slot for an absent key), so the buckets and the iteration order
that `InferCtx.solution_entries` gives `check_leaks` are the Rust map's.

### `Tag` cannot key a `Map`

`Tag` (and `Ty`) derive `Eq` but not `Hash`, so the Rust `FxHashMap<(RowVar, Tag), Span>`
(`tag_spans`, only looked up) became a `Vec<(RowVar, Tag, Span)>` searched linearly
(`errors_tag_span`, `errors_set_tag_span`). It holds only tags that record capabilities and
entered with a position, so it stays short.

### Smaller ones

- A leading-dot `.Some(x)` as the first arm's value of an unannotated `let x = match ..` (also
  `let span = .Some(..)`) is `dot_call`; annotate the `let`. Already in `friction/types-layer.md`.
- `.Cap(..)` / `.Set(..)`: no positional rest in variant patterns; write `.Cap(_, _)`.

## Part: emela/types (body/effects, body/suspend)

What got in the way while porting `body/effects.rs` and `body/suspend.rs` on Blood v0.0.19.

### A closure capturing `mut s` inside a loop over a moved loop binder's field

```blood
for w in move withs {
    for e in w.entries {
        let effect = e.effect.map_args { a => s.ctx.resolve(a) }   // accepted
        for t in e.own {
            own.push(t.map_args { a => s.ctx.resolve(a) })          // LenderKilled
        }
    }
}
```

The same closure one loop level up is accepted. Workaround (`BodyInfer.check_handler_cycles`,
`BodyInfer.resolve_supplier`): `effects_resolve_tag(mut s.ctx, t)`, a plain loop over the type
arguments with no closure.

### A `view Vec<T>` from `get_view` is not a `[T]`

`s.quantified_lambdas.get_view(body)` gives `Option<view Vec<CapElem>>`; passing the payload to a
`[CapElem]` parameter is a type mismatch (`expected [CapElem], found view std.Vec<CapElem>`).
Workaround: `rigid.view_of()`.

### A leading-dot variant in a comparison has no expected type

`Option.Some(effect.def) != ob.allowed_external` must name the owner; `.Some(effect.def) != ..`
is refused ("the leading-dot call .Some has no expected type here").

### `s[a..b]` of a `str` parameter has no `.to_owned()`

The slice is typed `str`, and `.to_owned()` is only on views; `.clone()` gives the owned
string (`suspend_set_param`).

## Part: emela/types (body/with, body/items, body/bound)

What got in the way while porting `body/with.rs`, `body/items.rs` and `body/bound.rs` on Blood
v0.0.19.

### A closure capturing `mut s` over tags read from a resolved type

```blood
pub fn BodyInfer.record_member(mut s: BodyInfer, .., f: FnTy) {
    let ret = s.ctx.resolve(f.ret)
    let .Cap(effects, _) = ret else {
        return
    }
    ..
    for t in effects {
        resolved.push(t.map_args { a => s.ctx.resolve(a) })   // LenderKilled
    }
}
```

`effects` is a view into the local `ret`, not into `s`, and the same closure over an owned tag
(`tag.map_args { a => s.infer_written_caps(a) }` in `BodyInfer.infer_use`) is accepted.
Binding `ret` to a local first does not help. Workaround: a free function that takes only the
context, `with_resolve_tags(mut s.ctx, effects)`, whose closure captures `ctx` (the same shape
as `resolve_member_opened` in `body.blood`).

### Smaller ones

- `let handler = if s.in_handler() { s.current } else { .None }` is refused (`.None has no
  expected type here`); annotate the binding (`let handler: Option<DefId> = ..`). The same for a
  `match` whose first arm is a call and another arm `.None`.
- A closure passed to `SparseMap.update` may assign a captured local (`marked = .Some(..)` in
  `BodyInfer.report_item`), which is how the Rust `get_mut(..).and_then(..)` followed by a use
  of the element after the borrow is written; `body/items_tests.blood` checks that it works.

## Part: emela/types (body/handlers, body/members, body/capabilities)

What got in the way while porting `body/handlers.rs`, `body/members.rs` and
`body/capabilities.rs` on Blood v0.0.19.

### A view from `s.sigs.get(..)` does not always survive a `mut` borrow of `s.ctx`

`friction/types-body.md` says a sub-view of a `view` field survives a `mut` borrow of another
field. With a signature it is refused in some functions and accepted in others of the same shape:

```blood
pub fn BodyInfer.cap_member_ty(mut s: BodyInfer, cap: ExprId, tag: Tag, member: DefId) -> Ty {
    let args = s.sigs.base_of(tag).args
    if s.sigs.get(member) is .Some(sig) {
        let rest = sig.scheme.params.slice(n, sig.scheme.params.len())
        let (fresh, fresh_rows) = s.ctx.fresh_args(rest)   // LenderKilled
        ty = substitute(sig.scheme.ty, tys, rows)
    }
    ..
}
```

Hoisting the argument into a local (the receiver-before-arguments rule) did not help; using
`sig` after the `mut` call is what is refused. Workaround (`BodyInfer.infer_op`,
`BodyInfer.cap_member_ty`, `BodyInfer.infer_update`): copy the parts of the signature that are
needed (`params.slice(n, len)`, `scheme.ty.clone()`, `labels.clone()`) in a `match` that ends
the borrow, then call `s.ctx`.

### Smaller ones

- A positional pattern names every field: `.Set(..)` is refused, write `.Set(_, _)`.
- In a `match` whose arms are `.Some(t) => .Some(t)` and `.None => s.exprs.get(b)`, the first
  arm has no expected type: write `Option.Some(t)`.
- `blood lint` asks for `for ... { break true } else { false }` in place of a flag set in a
  search loop (`manual_for_else`), which fits the Rust `iter().any(..)` well.

## Part: emela/types (body: lambdas, methods, operators, args, refs, patterns, calls)

What got in the way while porting `body/{lambdas,methods,operators,args,refs,patterns,calls}.rs`
on Blood v0.0.19.

### A `Copy` value taken from a `for` element still counts as a borrow of the vector

```blood
pub fn assign<T: Copy>(move args: Vec<(Option<Label>, T)>) -> Vec<T> {
    let out: Vec<T> = []
    for arg in args {
        out.push(arg.1)     // view_escapes: `out` keeps `arg`, a `for` element borrowed from `args`
    }
    out
}
```

`T: Copy` does not make `arg.1` a copy for the ownership checker. Workaround
(`BodyInfer.assign_args`): `for arg in move args`, which consumes the vector, so the element is
owned.

### `.None => .None` needs an annotated binding

```blood
let callee = match callee_name {
    .Some(n) => Option.Some(n.clone())
    .None => .None          // unsupported_type: .None has no expected type here
}
```

The first arm names the enum, but the second arm is not inferred from it. Workaround: annotate
the binding (`let callee: Option<str> = match ..`), after which both arms can be `.Some`/`.None`.

### An enum literal passed to a borrowing parameter moves its payload

```blood
let name = s.program.def(def).name.clone()
let assigned = s.assign_args(.Some(name), ..)    // callee_name: Option<str>, a borrow
s.diags.push(.. ctor: name.clone() ..)           // use_after_move: `name` moved here
```

The parameter only borrows, but building `.Some(name)` moves `name` into the temporary.
Workaround (`BodyInfer.bind_ctor_pat`): `.Some(name.clone())`.

### A closure that takes `&mut Self` becomes a free function

The Rust `instance_sets` has a local closure `place(inferred, kind, this: &mut Self)`. A closure
cannot be bound to a local, so it is the private free function `refs_place(mut s, ..)`; the
same for the two `ty.visit` closures of `infer_lambda`, which became `lambdas_has_quant`.

## Part: emela/types/oracle

What got in the way while porting the driver's wording of type diagnostics
(`crates/emela-driver/src/diagnostic/types.rs`) and its test collection to Blood v0.0.19. Newest
last.

### A `const` of type `str` or `Ty` is a view where an owned value is taken

```blood
pub const NOTE: str = "experimental feature `option-error-operators`"
out.notes.push(NOTE)                 // convention_mismatch: takes argument 2 by `move`, but this argument is `view`
emela.types.Ty.list(emela.types.INT) // same, for `Ty.list(move elem: Ty)`
let note: Option<str> = .Some(NOTE)  // ok
```

Workaround: `.clone()` the constant (`out.notes.push(NOTE.clone())`).

### An array literal bound by `let` is a fixed array, not a `Vec`

```blood
let diagnostics = [a, b]
drop_bound_item_helps(mut diagnostics, ...)   // type_mismatch: expected `std.Vec<Rendered>`, found `[Rendered; 2]`
```

Passing the literal straight to a `Vec` parameter works; a `let` without a type does not.
Workaround: `let diagnostics: Vec<Rendered> = [a, b]`.

### `test` cannot name a field

The driver's `TestDef` has a field `test`. In Blood `test` is a keyword:

```blood
pub struct TestDef { pub test: TestFn }   // syntax_error: `test` is a keyword; use `r#test` to name it
```

Workaround: `r#test`, also at every use (`d.r#test.name`).

### A field of a call's result cannot be moved into a `move` parameter

```blood
resolve_tests(p.hir, collect_tests(...).tests)   // convention_mismatch: takes argument 2 by `move`, but this argument is `view`
```

The temporary holding the struct is not consumed by taking one field. Workaround: the callee
borrows the vector and clones each element it keeps.

## Refactoring pass (end of M1)

What got in the way while applying `requires`/`ensures`, `defer` and seeded tests to
`emela/types` on Blood v0.0.19.

### A `requires` clause that calls a function is refused with a misleading message

```blood
priv fn Tarjan.lower(mut t: Tarjan, v: DefId, to: u64) requires t.nodes.contains(v) { .. }
// totality_violation: a definition held to totality returns on some path: make every path
// diverge (`loop { }`, `fail`, `continue`) or let it return a value
```

The clause must be total, and `Map.contains` (a loop) is not; the message speaks of the
function's paths instead. Comparisons of lengths and fields of the parameters, `is` patterns
and indexing are accepted (`requires q.len() == tys.len()`, `ensures { r => r is .None ||
(r is .Some(p) && p[0] == start) }`). Workaround: state only such clauses, and keep the rest in a
doc comment.

### No `contains` on a slice

`caught.contains(x)` with `caught: [CaughtArm]` is `dot_call: no method .contains`; `Vec` has
it. Workaround: `std.slice.any`, parenthesized in a condition (`if (caught.any { c => c == x })`),
since a trailing closure is not allowed unparenthesized there.

### A `priv` companion is not visible from another file of the same namespace

`priv struct TestRng` in `ty_tests.blood` can be named from `sparse_tests.blood` (both
`namespace emela.types`), but `TestRng.new(seed)` is `trait_impl: no trait impl providing new`.
Workaround: `pub` on the struct and its companions (the file is a test file).

### A layer's `let` state cannot be mutated by its ops

```blood
pub layer Diags.Collect: Diags {
    let out: Vec<str> = []
    fn report(d: str) { out.push(d.clone()) }   // cannot_mutate_immutable_borrow
}
```

`std.cell.Cell` needs `Copy`, so a collecting service needs `Shared<Mutex<..>>` and a control
service. This is why the diagnostics stay a `mut diags` vector (`refactor/types.md`).
