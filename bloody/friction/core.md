# Blood friction: emela/core

What got in the way while porting `crates/emela-core` to Blood v0.0.19. Newest last. The groups
that ported `opt/` in parallel wrote their own notes; they are the sections after the coordinator's.

## No lookup in enclosing namespaces

Code in `namespace emela.core.opt.reduce.beta` cannot name `emela.core.Expr` as `Expr`
(`unbound_name: Expr is not bound; did you mean emela.core.Expr`). Every IR type in every pass is
written in full (`emela.core.Expr`, `emela.core.TypeId.INT`, `emela.core.build.int(1)`).
Workaround: none; leading-dot variants (`.Let { .. }`, `.Some(x)`) shorten patterns and
constructors where the type is known.

## A closure cannot call the function that passed it

```blood
pub fn size(e: Expr) -> u32 {
    let n: u32 = 1
    e.for_each_child { c => n += size(c) }   // unsupported link: bad_callback
    n
}
```

Every recursive walk of the Rust IR (`e.for_each_child(&mut |c| walk(c, ..))`) has this shape.
Workaround: the closure calls a one-line `priv` helper (`size_child`) that calls `size`.

## A tree of enums is edited by taking nodes out

`match` copies payloads (also in `pome.md`), and `if mut .. is` is unsupported, so the Rust passes'
`&mut Expr` walks have no direct counterpart. Workaround: `let old = e.take()` (a `()` placeholder
via `std.mem.replace`), `match move old { .. }`, and assign the rebuilt node back
(`Expr.for_each_child_mut`). Each visit reallocates the node's cell.

## A view local cannot step down a tree

```blood
let cur = e
while cur is .Let { body, .. } { cur = body }   // LenderKilled
```

Workaround: a stateful loop carries the view:
`loop (cur: view Expr = e) { match cur { .Let { body, .. } => continue(body), _ => break .. } }`.

In Blood 0.0.21 the example is still refused, and with a counter in the loop (`d += 1` after `cur =
body`) `blood load` does not end (it was stopped after 90 seconds).

## A view two indexings deep cannot be returned

`fn Module.variant(m: Module, c: CtorRef) -> view VariantDef from { m } { m.enums[i].variants[j] }`
is `view_escapes`; one indexing (`m.functions[i]`) is accepted. Workaround: return a copy.

Fixed in Blood 0.0.21: `m.enums[i].variants[j]` can be returned as `view VariantDef from { m }`.
`Module.variant` still returns a copy (37 callers would need `.to_owned()` where they keep it).

## Pushing a field of `p` into another field of `mut p`

`p.out.push(p.m.functions[i].name)` (with `p.m: view Module`) is `LenderKilled`, and
`v.expect(t, v.t.m.locals[i].ty, "value")` is `aliased_call_arguments`, although the read and the
written places are disjoint fields. Workaround: compute the read side into a local first, with
`.clone()` for a `str`.

Fixed in Blood 0.0.21: both calls are accepted in place. The locals that remain are harmless.

## No addresses of values

The Rust `Typer` caches the type at the end of a `let` chain by node address (`*const Expr`).
Blood has no address of a value. Workaround: no cache; asking at every node of a chain walks it
again (O(n²) for that pattern; the results are the same).

## No `unreachable!`

There is no panic function. Workaround: `assert false` (it traps outside tests too), then a
fallback value of the expected type.

## `[T]` has no `get_cloned`

`args.get_cloned(i)` works on `Vec` but not on a slice parameter. Workaround: an explicit bounds
check.

## `recur` is a keyword

A local named `recur` (from Rust's `let recur = Expr::Recur(..)`) is a syntax error. Workaround:
rename.

## `blood test` does not check what no test reaches

`ir/dump.blood` had view and aliasing errors that `blood test emela/core` did not report, since no
test called `dump` yet; `blood check emela/core` did. Workaround: run `blood check` before each
commit, as `AGENTS.md` says.

## `bool_param_flag` asks for a different signature than the Rust helper

`build::call_op(handler, effect, op, args, fails: bool, suspends: bool)` is reported by the lint,
which has no per-item allowance. Workaround: `emela.core.build.CallMarks { fails, suspends }`.

## Group analysis: `opt/analysis` and `opt/reduce/bounds`

What got in the way while porting `opt/analysis/mod.rs`, `callgraph.rs`, `effect.rs`, `ranges.rs`
and `opt/reduce/bounds.rs`. Newest last.

### No `Any`, no downcast

The Rust analysis cache stores `Box<dyn Any>` and a getter downcasts to the type it asks for
(`cache.get::<u32>(id)`). Blood has no type-erased value. Workaround: an enum of the types the
cache can hold (`Cached`) and a trait with a static constructor and a static projection
(`CacheValue.into_cached`, `CacheValue.from_cached`), so `cache.get<u32>(id)` still misses on a
value of another type. Every new cacheable type needs a variant and an impl.

### No associated types or consts in traits

`trait Analysis { type Output; const ID: AnalysisId; fn analyze(..) }` has no direct counterpart.
Workaround: the output is a trait type parameter (`Analysis<O>`), and each analysis has a
companion const (`pub const Effect.ID: AnalysisId = ..`).

### No `i128`

The range analysis keeps its bounds in `i128` so that bound arithmetic is exact before it is
narrowed to a width. Blood stops at 64 bits. Workaround: `i64` bounds with checked arithmetic (an
overflow is outside both widths, so it answers Top as the exact bound would), an explicit
`Edge.Empty` where `v - 1` / `v + 1` leaves `i64`, and a sign-and-magnitude `Step` for the one
value (`2^63`, from `i - Int64.MIN`) an induction step can take beyond `i64`. Each of these is a
proof obligation a reader has to check; a 128-bit integer (or `std.i64.widening_mul`/`i128`
in `std.num`) would remove them. (`std` has no `i128` anywhere in v0.0.19.)

### `for x in v` refuses a `view Vec<T>` from `Map.get_view`

```blood
let .Some(targets) = callees.get_view(caller) else { continue }
for callee in targets { .. }   // type_mismatch: found `view std.Vec<FnId>`
```

Workaround: an index loop (`for j in 0..targets.len() { let callee = targets[j] .. }`).

### `[T]` has no `contains`

`vars.contains(entry.var)` on a `[Local]` parameter is `dot_call` refused (a `Vec` has it).
Workaround: a three-line `contains_local` helper.

### `@skip` does not stop name resolution

A test that names a function another branch has not merged yet (`uses.analyze`) is refused at load
even with `@skip("pending: ..")`, and the refusal stops the whole test file. Workaround: keep the
test out of the file until the dependency is merged.

### `match move place.field` on a loop element

```blood
for arm in mut arms {
    let guard = match move arm.guard { .. }   // move_from_index
}
```

Workaround: `let taken = std.mem.replace(mut arm.guard, .None)` and `match move taken`.

## Group reduce1: `opt/reduce/{zeta,beta,eta,fold,algebra}`

What got in the way while porting `opt/reduce/{zeta,beta,eta,fold,algebra}.rs` to Blood v0.0.19.
Newest last.

### No `wrapping_div` or `wrapping_rem` on the signed integers (`wrapping_neg` came in 0.0.21)

`std.i32` and `std.i64` have `wrapping_add`, `wrapping_sub` and `wrapping_mul`, but not the other
three that constant folding needs. `MIN / -1` and `MIN % -1` trap even under `@overflow(wrap)`.

```blood
let q = std.i32.MIN / -1   // traps: integer_overflow
```

Workaround (`opt/reduce/fold.blood`): `wrapping_div_i32(a, b)` returns `a` when `a == MIN && b ==
-1`, `wrapping_rem_i32(a, b)` returns `0` when `b == -1`. (0.0.21 adds `std.i32.wrapping_neg` and
`std.i64.wrapping_neg`, which negation now uses.) Checked against Rust's results for the edge cases (signs of `/` and
`%`, `MIN` by `-1`, overflowing products).

### Every recursive walk needs a one-line helper

Each pass recurses through `Expr.for_each_child` / `for_each_child_mut` with a closure that calls
the walking function, which Blood refuses at link time (`bad_callback`). Every walk here (11 of
them across the five files) has a `*_child` twin that only forwards to it. The workaround is the
one in `tail.blood`.

### `Vec.pop` fails instead of answering an `Option`, and `Option` has no `take`

β pairs the parameters and arguments from the end. `while (try args.pop()).ok() is .Some(arg)`
works; taking the one expansion out of an `Option<Expr>` is
`std.mem.replace(mut expansion, .None)` matched by `move`.

## Group reduce2: `opt/reduce` (mod), `iota`, `delta`, `cse`

What got in the way while porting `opt/reduce/mod.rs`, `iota.rs`, `delta.rs` and `cse.rs`.
Newest last.

### A `match` binding on a read parameter is a view, so an owned result needs `.clone()`

```blood
priv fn copy_pat(mut m: Module, p: Pat, ..) -> Pat {
    match p {
        .Lit(lit) => .Lit(lit)   // moved_read_param / view_escapes
        ..
    }
}
```

The error is reported at a later call (`copy_pat(mut m, r, ..)`: "`m` holds a view of local `r`
past its scope"), not at the arm that keeps the view, which made the first one hard to find. The
same holds for a `Lit` put into a `Map` while the module it came from is changed afterwards
(`literal_consts.insert(id, lit)` before `each_body(mut m)`: `live_view`). Workaround:
`.clone()` every `str`-carrying payload (`Lit`, `str`, `Option<str>`) that goes into the result.

### `blood check FILE` on a file with only a namespace

`opt/reduce.blood` holds only the kernel's documentation (Blood has no re-exports, so Rust's
`pub use` lines have no counterpart). `blood check emela/core/opt/reduce.blood` answers
"no matching definitions"; `blood check emela/core` checks the package as usual. Workaround: check
the package.

### Evaluation order inside one constructor

δ's copy allocates fresh locals and interns types while it walks the callee, so the order of the
allocations is the numbering of the copy's locals. Rust evaluates struct fields in the order
written; the Blood port does not rely on the order Blood evaluates the fields of
`.Let { var: copy_local(..), value: copy_expr(..)?, .. }` and puts every allocating step in a
`let` of its own. Not a defect found, only a rule nobody wrote down for us to rely on.

## Group fusion: `opt/fusion`

What got in the way while porting `crates/emela-core/src/opt/fusion` to Blood v0.0.19.

### A closure in an `if` block, then a call through a function pointer: `UseUninit`

```blood
pub fn go(mut c: Ctx, b: Big, budget: u32) -> u32 {
    let n: u32 = 0
    if budget > 0 {
        let k: u32 = 0
        each(mut c) { c2 => k += count(mut c2, b) }    // captures the read parameter `b`
        n += k
    }
    for entry in table() {                              // Vec<Option<fn(mut Ctx, Big) -> u32>>
        let .Some(f) = entry else { continue }
        n += f(mut c, b)    // [lower] unsupported ownership: BIR ownership rule UseUninit
    }
    n
}
```

`run_with_budget` has this shape (the forwarding step's `each_body` closure, then the registry's
law bodies). In the real file the error pointed at `law.body()`, not at the call. Workaround: the
closure moved to its own function (`forward_all`), which takes the parameter and returns the count.

### The same `*_child` helper for every recursive rewrite

Every Rust `crate::tail::for_each_child_mut(e, &mut |c| rewrite(m, c, ..))` needs a one-line
`priv fn rewrite_child` (`bad_callback`), so each of the eleven recursive walks in the fusion
modules has a twin.

### No views in a struct or a `Vec`

`CoreCall` (list.rs) borrows the parts of a call (`&'a [Expr]`), and `forward::first_hole`
collects `Vec<&Expr>` to scan an argument sequence. Workaround: `CoreCall` owns clones of the
parts; the sequence is scanned element by element with a small `Scan` enum (`Done(bool)` / `Next`).

### Dump text in a block string needs every `$` doubled

The expected dumps of the tests contain builtins such as `@$Array.get_or`; in a `"""` block string
`$Array` interpolates. Workaround: the generator of the expected text doubles each `$`.

## Group loop: `opt/loop` and `opt/ceval`

What got in the way on Blood v0.0.19. Newest last.

### `test` and `recur` are keywords; `loop` is fine as a namespace segment

```blood
let .Some(test) = find_test(body, bound) else { .. }       // syntax_error: `test` is a keyword
priv fn recur(move args: Vec<Expr>) -> Expr { .Recur(args) } // syntax_error: `recur` is a keyword
```

The Rust local `test` (unswitch) and test helper `recur` (invariant tests) were renamed `fused`
and `recur_`. `namespace emela.core.opt.loop` is accepted although `loop` is a keyword, so the
Rust module name is kept.

### `Set.insert` returns `bool`, which a `()` arm block refuses

```blood
.Bind(local) => {
    bound.insert(local)   // type_mismatch: expected `()`, found `bool`
}
```

Workaround: `let _ = bound.insert(local)`. Only the arm in a function whose last expression is the
`match` is refused; the same call in a `for` body passes, so the rule is easy to miss.

### No `wrapping_div`, `wrapping_rem` or `wrapping_shl` on `i32`/`i64` (`wrapping_neg` came in 0.0.21)

`std.i32` has `wrapping_add`/`sub`/`mul` only. The interpreter writes `MIN / -1 = MIN` as
`if b == -1 { std.i32.wrapping_neg(a) } else { a / b }`, `MIN % -1 = 0` likewise, and relies on a plain `x << n` (checked only for `n < 32`) for
`wrapping_shl`.

### No thread with a chosen stack size; deep recursion crashes at a few thousand frames

The Rust pass runs on a thread with a 1 GiB stack so that its recursive interpreter can nest
100,000 evaluations. A Blood test thread overflows (`signal 4`) between 50,000 and 200,000
frames of a trivial recursive function, and the recursive interpreter (about five frames per
nested evaluation, at `--dev` and `--release` alike) overflowed between 2,500 and 3,000 nested
evaluations, even after splitting `eval_inner` into one small function per construct.
Workaround: the interpreter is a machine with explicit stacks (`K` continuations and a value
stack in vectors), which keeps Rust's `MAX_DEPTH` of 100,000 and its evaluation order.

### No addresses of tree nodes, no `Rc`

The Rust interpreter's closures point at their lambda with `*const Expr`, a cache of free
variables is keyed by `*const Expr`, and the memo keys data by `Rc::ptr_eq`. Workaround: function
bodies and evaluated expressions are compiled into a node arena with lambdas in a table (an index
is the address), and compound values live in a heap `Vec<Obj>` (an index is the identity). The
heap needs explicit truncation and compaction where Rust frees by reference count.

### `Vec.insert` fails `NotFound`

`table.insert(0, x)` (Rust's `Vec::insert`) must be handled. The `Provide` evaluation builds the
table in its final order instead.

### A `view` returned from a match on a tuple escapes

```blood
match (v, t) {                      // t: an owned `Type`
    (.Ctor(c, fs), .Enum(id, args)) => .Some(.Ctor { ctor: c, ty_args: args, args: es })
}
```

`args` borrows the temporary tuple, and the checker reports `view_escapes` on an unrelated local
(`es`) with four "borrowed here" sites. Workaround: `ty_args: args.clone()`.

## Group lower-expr: `lower/{expr,operators,call,local_fn,suspend}`

What got in the way while porting these files on Blood v0.0.19. Newest last.

### A closure cannot move a value it captures

```blood
let built = emela.core.named.in_written_order(mut cx.module, args) { move positional =>
    Target.apply(move target, move positional)   // unsupported closure: a closure is second-class
}
```

The Rust `named::in_written_order(&mut m, args, |args| target.apply(args))` hands the closure an
`FnOnce` that consumes `target`. Workaround (`Lowerer.call`): the target goes into an
`Option<Target>` local, the closure captures it `mut`, and a one-line helper `apply_taken` takes
it out with `std.mem.replace(mut slot, .None)`. Every Rust `FnOnce` callback that consumes a
captured value has this shape.

### `.to_owned()` on a payload bound by `match` on a view

```blood
let tags: Vec<Tag> = match cx.types.exprs.get_view(id) {
    .Some(.Cap(tags, _)) => tags.to_owned()   // dot_call: no method `.to_owned` on `std.Vec<Tag>`
    _ => ..
}
```

A binding of a nested pattern under a `view` scrutinee is already an owned copy here (`match`
copies payloads), so `.clone()` is the method; on `cx.ctors.get_view(d)` matched as `.Some(c)`
the binding is a `view CtorRef` and needs `.to_owned()`. Which one applies is only told by the
checker. Workaround: `ArenaMap.get` (an owned copy) wherever the value is small, `.clone()` on
nested payloads.

### A `match move` arm with a guard keeps its bindings as views

```blood
match move lambda {
    .Lambda { params, ty, body, suspends } if at_call => .Lambda { .., body: .Let { .., body }, .. }
    other => ..                     // view_escapes: `body` is a borrowed view
}
```

Without the guard the same arm moves `body` out. Workaround (`bind_op_handler`): test the
condition with an `if` before the `match`.

### The arms of a `match` on an HIR item, decided before lowering

`Lowerer.path` and `Lowerer.callee` match on `cx.hir.item(def)` with guards that call `cx`
(`cx.has_generic_tags(def)`, `cx.is_state_run(def)`) and arms that take `mut cx`. Not refused,
but each arm's payload is a view of `cx`; to keep the arms readable they first classify the item
into a small `@derive(Copy)` enum (`PathKind`, `CalleeKind`) with a read-only companion, then
lower by that. The same for the pattern of a block statement (`BindingKind`).

## Group lower-handler: `lower/{handler,with,member,builtin_handler}`

What got in the way while porting `lower/handler.rs`, `with.rs`, `member.rs` and
`builtin_handler.rs`. The port went through with few surprises; these are the ones worth knowing.

### A leading-dot variant in a `match` arm needs the `let`'s type

```blood
let chosen = match in_with {
    .Some(c) => .Some(c)          // dot_call: `.Some` has no expected type here
    .None => cx.opened_cell
}
```

Workaround: annotate the `let` (`let chosen: Option<(emela.core.Local, bool)> = ..`).

Fixed in Blood 0.0.21: the arms take the type from the `match` without the annotation.

### `fail` is a keyword; `$` in a constant string

The Rust helper `fn fail(ctor)` is `fail_error` here. The hidden operation `"$cell"` is written
`"$$cell"` (a bare `$cell` interpolates a variable named `cell`, and the functions around it have
a local of that name).

### No tuple type alias for map keys

The Rust `type LayerKey = (usize, Vec<(DefId, usize)>)` keys three maps. Blood has no type alias;
a `priv struct LayerKey { origin, path }` with `@derive(Eq, Hash)` stands in, which reads better
than the tuple anyway.

### HIR payloads must be copied before calling `mut cx`

As in `friction/types.md` ("A view read through a `view` field borrows the whole struct"):
`handler`, `open_inner` and `with` clone the `HandlerItem` (and `with`'s caller must pass a copy
of the `WithItem`s) before lowering anything, since every step takes `mut cx`.

## Group lower-host: `lower/{fiber,host,derive_std,builtin_impls}`

What got in the way while porting `lower/fiber.rs`, `host.rs`, `derive_std.rs` and
`builtin_impls.rs` on Blood v0.0.19. Newest last.

### A closure taking `mut cx` cannot be given a view when `cx` has view fields

```blood
priv fn Lowerer.match_ctors(mut cx: Lowerer, d: Deriving, x: Local, body: (mut Lowerer, Ctor, [Local]) -> Expr) -> Expr {
    for c in d.ctors {
        let xs: Vec<Local> = ..
        let made = body(mut cx, c, xs)   // view_escapes: `cx` holds a view of local `xs` past its scope
        ..
```

`Lowerer` has `view` fields (`hir`, `types`, ...), so the checker assumes the closure may store
`c` or `xs` in `cx`. The same shape with `Builder` (no view fields, `builtin_impls.blood`) is
accepted. Workaround: the Rust closure arguments of `match_ctors` and `by_tag` became small
`@derive(Copy)` enums (`CtorBody`, `TagBody`) that the helper matches to call the right function.

### `Map.get_view` of a `Copy` value is a view

`found = .Some((def, id))` with `cx.fns.get_view(key) is .Some(id)` is `type_mismatch` (found
`view FnId`). Workaround: `cx.fns.lookup(key)`, which copies.

### `Module.ty(..).clone()` stays a view

`let ty: emela.core.Type = cx.module.ty(f).clone()` is `type_mismatch` (found `view Type`).
Workaround: `.to_owned()`.

### No `Vec.split_off`, and `Vec.remove` fails

`items.remove(0)` and `binds.split_off(at + 1)` (`wrap_task_items`) have no direct infallible
counterpart. Workaround: `reverse`, `pop` and `reverse` again, and `truncate`.

### No `Path::parent` in `emela.resolve.path`

`Lowerer.external` takes the directory of a module's path (`Path::parent`). Workaround: a private
`path_parent` in `host.blood` over `emela.resolve.path.components`. It belongs in
`emela.resolve.path` beside `join` if another stage needs it.

### Handler implementations are copied in `unannotated_reachable`

The Rust walk keeps `&Expr`s of handler operations in a map and a stack until they are needed
(no views in a `Vec` or a `Map`, as in `opt/fusion`). Workaround: the operation lambdas are
cloned into the map and the stack.

## Group tests-a: `tests/{lower,dump,mono,opt,main}.rs`

What got in the way while porting the integration tests of lowering, the dump, monomorphization
and the pipeline. Newest last.

### `r#"…"#` ends inside an Emela interpolation

The Emela test programs write `"#{s}@#{t}"`, and `"#` closes a `r#"…"#` literal. Workaround:
every Emela source is a `r##"…"##` literal (a raw string keeps a leading newline, so the source
starts on the line of the opener, where the Rust `"\` continuation started it).

### A `for` element of `str.split` is a view

`for part in out.split("\n\n") { mine.push(part) }` is `convention_mismatch` (`push` takes by
`move`), and `return part` is `view_escapes`. Workaround: `part.clone()` at each push and return.

### `str.find` fails instead of answering `Option`

The Rust `s.find(pat)` is an `Option<usize>`; here it fails `NotFound`. Workaround:
`s.find(pat) ?? std.u64.MAX` and a sentinel test. There is no `matches(pat).count()` either; a
`find_from` loop counts.

### A helper's `assert_msg` needs `std.test.Asserts`

`std.test.assert_msg` in a `priv fn` helper of a test file is `service_wiring` until the helper
says `needs { std.test.Asserts }` (a plain `assert` needs nothing).

### `provide { std.sys.Host, std.sys.Clock }` is refused

```blood
provide { std.sys.Host, std.sys.Clock } { .. }   // unsupported construct: provide
```

Workaround: `provide { std.sys.Host }` alone; `std.sys.Clock` has a default layer, so
`std.time.Timer.start()` works inside it.

### No counterpart of `#[ignore]`, and `conditional_assert` has no allowance

The Rust `mono::measure` is `#[ignore]`d and returns when `EMELA_MONO_BENCH` is unset. `@skip` is
the only way to keep it out of a run, and the lint refuses a test whose every check sits behind
the early return (also under `@skip`). Workaround: `@skip("a measurement, run by hand (ignored in
Rust)")`, and the branch without the variable fails instead of returning.

## Group lower-hub: `lower.rs`, `lower/types.rs`, `lower/traits.rs`

What got in the way while porting the hub of lowering on Blood v0.0.19. Newest last.

### `.to_owned()` on a view, `.clone()` on a field read through one

```blood
let ty = match cx.types.sigs.get(def) {               // Option<view Signature>
    .Some(sig) => sig.scheme.ty.to_owned()            // dot_call: no method `.to_owned` on `Ty`
    .None => emela.types.UNIT.clone()
}
```

The view returned by `get_view` / `Signatures.get` needs `.to_owned()` (its `.clone()` is the same
view), but a field read through that view is typed as an owned `Ty` / `Vec<T>` and refuses
`.to_owned()`; it takes `.clone()`. And `d.to_owned().head` passed to `Vec.push` is refused as a
view (`convention_mismatch`) until the owned copy is bound by `let` first. Workaround: `.clone()`
on every field reached through a view, `.to_owned()` only on the view itself, and a `let` before
taking a field of the copy.

### A borrowing `for` over a local `Vec` of owned copies, then a `mut` call

```blood
let heads: Vec<emela.types.ImplHead> = []       // filled with `h.to_owned()` from `cx.types`
for head in heads {
    let pattern = cx.ty(head.self_ty)            // LenderKilled at the `for`
}
```

The elements are owned copies and `cx.ty` does not touch `heads`, yet the loop is refused.
Workaround: `for head in move heads` (the vector is not used afterwards).

Fixed in Blood 0.0.21. `for head in move heads` stays: the vector is not used afterwards.

### Every HIR item is copied before lowering it

The Rust `Lowerer` copies `self.hir` (a `&'a Program`) into a local and matches on its items while
calling `&mut self` methods. Here `cx.hir.item(def)` is a loan of `cx`, so `define_fn` copies the
whole item (`i.to_owned()`) and the type-reading methods copy the parts of a signature
(`f.view().params.clone()`, `sig.scheme.ty.clone()`) before calling `cx.ty`. `Lowerer.expr_ty`
returns a copy of the type for the same reason. Workaround: the copies; the IR is the same.

## Group mono: `mono/`

What got in the way while porting `mono.rs` and `mono/{capability,derive,debug}.rs` to Blood
v0.0.19. Newest last.

### A view read through a `view` field borrows the whole struct

```blood
pub struct S { m: view M, out: Vec<u64> }

pub fn S.direct(mut s: S, i: u64) -> u64 {
    let f = s.m.fns[i]        // a view into the module `s.m` views
    let n = s.bump(f.tp)      // LenderKilled: lender was overwritten or dropped while a loan was live
    n + f.params.len()
}
```

The Rust pass reads the input (`self.m`, a shared reference) while it writes the output
(`self.out`) all the time; in Blood a view taken through `mono.m` is a loan on `mono`, so any
`mut mono` call ends it. Workaround: copy the scalars and small vectors the function needs
before it changes `mono` (`Mono.target`, `Mono.effect`, `Mono.root`, `Mono.bind`), and walk an
old body through the input passed as a separate parameter from the entry
(`Mono.run(m)`, `Mono.define(m, ..)`), which is not a loan on `mono`.

### Forwarding `s.m` as a parameter is refused once the callee is in a recursive cycle

```blood
pub fn Mono.target(mut mono: Mono, f: FnId, args: [TypeId]) -> Target {
    mono.target_in(mono.m, f, args)   // aliased_call_arguments: argument 2 uses the same place argument 1 lends `mut`
}
```

The same wrapper over a callee that calls nothing back (`S.with_m(s.m, i)` in a scratch package,
or `root_type_args`) passes. `target`, `effect`, `bind`, `root` and `define` reach themselves
through `emela.core.subst_type` → `TypeStore.map_effect` → `Mono.effect` → ..., and there the
checker assumes the parameter may reach `mono`. Workaround: copies, as above.

### No `mut` borrow in a struct, so no short-lived substitution stores

Rust substitutes through `Subst { mono: &mut Mono, args }` and `KeySubst`, which differ in one
`TypeStore` method, and capability's `InstanceSubst { finder: &mut Finder, args }`. Workaround:
`Mono` and `Finder` are the `TypeStore` themselves, with the substitution's type arguments in a
field (`subst_args`, and `subst_key` for which of the two Rust stores it stands for), saved and
restored around each `subst_type` because substitutions nest (`map_effect` substitutes the
effect's own type arguments).

### `str` slices: `.to_owned()` is refused, a returned slice is a view

`text[start..].to_owned()` is `dot_call` refused (slicing a `str` without a `view str`
annotation already gives a `str`), but returning `rest[..end]` from a function is
`view_escapes`. Workaround: `rest[..end].clone()` at the return.

## Group tests-c: `tests/reduce`

What got in the way while porting `crates/emela-core/tests/reduce/*.rs` (the integration tests of
the reduction rules) to Blood v0.0.19. Newest last.

### A `"""` block string ends without the last newline

Almost every test program in Rust is `"\` + lines + `}\n"`, so it ends with a newline. A block
string drops the newline before the closer:

```blood
let s = """
    fn main() {}
    """
assert s == "fn main() {}"      // not "fn main() {}\n"
```

Workaround: an empty line before the closing `"""`. Block strings also process escapes and `$`, so
an Emela string escape in a test program is written `\\r\\n`, and `$` is `$$`. A script compared
every multi-line program of the Rust files with the Blood block strings after these rules; all
matched.

### A `str` slice split into parts cannot leave the function

```blood
priv fn body_of(ir: str, name: str) -> str {
    let start = ..
    ir[start..].split("\n\n").get_cloned(0) ?? ""   // view_escapes: borrows `ir`
}
```

`ir.split(..).get_cloned(1)` on the parameter itself is accepted; only the slice is refused.
Workaround: `let rest: str = ir[start..].clone()` first, then split `rest`.

### `assert` takes no message

The Rust tests attach the dump or the `Stats` to every check (`assert!(main.contains(..), "{ir}")`).
A Blood `assert` shows the two sides of a failed `==`, but a failed `main.contains(..)` or
`stats.zeta > 0` shows neither the dump nor the counters. Once lowering is merged, a failing test
here has to be rerun with a `dbg(ir)` added by hand. Workaround: none; the messages are dropped and
a comment states what a bare `assert false` (the Rust `panic!`/`expect` helpers) means.

### Closures kept in a local or an array

The Rust tests build a node twice with `let tuple = || Expr::Tuple(..)`, and
`each_implemented_rule_can_be_turned_off` keeps seven `fn(&mut Rules)` closures in an array; the
ceval test helper `count(e, pred: &dyn Fn(&Expr) -> bool)` passes its predicate on through the
recursion. None of these is possible (closures are second-class, and a closure cannot call the
function that passed it). Workaround: a `priv fn` per closure (`held_tuple`, `times_two`), an enum of
the cases with a function that applies one (`TurnOff` / `turn_off`), and an enum of the two
predicates the tests use (`Node.Div`, `Node.Dbg`).

### No `const` of a struct built from a function call

`const ZETA: Rules = Rules { zeta: true, ..Rules::none() }` and the `const PROGRAM: &[(&str, &str)]`
inputs have no counterpart. Workaround: a `priv fn zeta() -> emela.core.opt.Rules` (and
`priv fn program() -> Vec<(str, str)>`) called where the constant was named.

Fixed in Blood 0.0.21: `const ZETA: Rules = Rules { zeta: true, ..Rules.none() }` and a `const`
array of tuples are accepted (a slice type `[(str, str)]` is still `view_escapes`). The test helpers
stay functions.

## Group tests-b: `tests/analysis/{effect,properties}`, `tests/fusion/*`

What got in the way while porting the integration tests of the effect analysis, the analysis
properties and the fusion laws. Newest last.

### A `"""` block string has no final newline

The Rust fixtures are `"\` strings that end with a newline. A block string drops the newline
before its closing `"""`:

```blood
let s = """
    fn a() {}
    """
assert s == "fn a() {}"   // passes; "fn a() {}\n" does not
```

Workaround: an empty line before the closing `"""` keeps the final newline, so the source is the
Rust one byte for byte.

### A tuple literal cannot take a read parameter

`lower_files([("main.emel", source)])` inside `fn module(source: str)` is `moved_read_param`: the
tuple owns its fields. Workaround: `source.clone()` in the tuple.

### Only a test can provide `std.sys.Host`

A helper that wraps the file reads of the cases (`provide { std.sys.Host } { try cases() }`) is
refused with `service_wiring` ("only a program root grants it"). The Rust tests `include_str!`
the driver's programs, so there is no I/O at all. Workaround: the helper declares
`needs { std.sys.Fs }` and every test that uses it writes
`let all_cases = provide { std.sys.Host } { cases()? }` itself.

## Group tests-a: `emela-lir` integration tests (`from_core`, `heap`, `analysis/{consistency,escape,ownership,reach_program}`)

What got in the way while porting these LIR integration tests. Newest last.

### No type aliases for the analysis results

The Rust tests name `EscapeSets`, `ParameterSummary`, `LiveSets` and `UniqueRefs`
(`type UniqueRefs = FxHashMap<FnId, FxHashMap<StmtId, FxHashMap<VarId, Fact<bool>>>>`). The skill
docs name no plain alias (`type T = U where ..` makes a refined type). Workaround: every helper signature
spells out the map, e.g. `Map<emela.lir.FnId, Map<emela.lir.StmtId, Map<emela.lir.VarId,
emela.lir.opt.analysis.Fact<bool>>>>`, which makes the signatures of `consistency_tests.blood`
hard to read.

### No `&mut` into a statement's field

`heap.rs` edits a suspension edge through `fn edge(f: &mut Function, s: StmtId) -> &mut
Option<Suspend>` and closures such as `|f, s| *edge(f, s) = None`. Blood returns no mutable
reference into a field. Workaround: `edit_edge(mut f, s) { e => .. }` takes the statement out
(`Function.take_stmt`), matches it by `move`, runs the closure on a local copy of the edge and puts
the rebuilt `let` back (`Function.set_stmt`); each Rust closure became a named helper
(`remove_edge`, `reset_state`, ...) that calls it.

### `emela.core.Builtin` has no `Show`

`assert!(..., "{op:?} by {by}")` prints the variant. Workaround: the message prints the qualified
source name from `Builtin.info()` (`Int.shift_left by -1`); only the message differs.

## Group tests-b: `emela-lir` `tests/opt/{borrow_call,closure_sra,dce,devirt,drop_spec,frame_prune,rc_borrow,sra,sra_records}`

What got in the way while porting these LIR integration tests to Blood v0.0.19. Newest last.

### A block string drops the newline before its closing line

```blood
let s = """
    fn main() {}
    """          // "fn main() {}", without the "\n" that Rust's "\
                 // fn main() {}\n" ends with
```

Workaround: every Emela program ends with an empty line before the closing `"""`, so the text
is the same bytes as the Rust literal (`"fn main() {}\n"`).

### `try f() catch { .. }` is refused as an unreachable arm

```blood
let at = try s.find(pat) catch { NotFound => .None }   // unreachable_catch_arm
```

`try` already turns the call into a `Result`, so the `catch` sees nothing to catch. Workaround:
`(try s.find(pat)).ok()` for Rust's `str::find`, or `s.find(pat) catch { NotFound => break }`
without `try`.

### No derived `Debug` text

Rust prints `frame_prune::Report` with `{report:?}` (the totals of the corpus scan). The Blood
struct derives `Copy, Eq` only. Workaround: a `report_debug` helper in the test that writes the same
`Report { edges: .., .. }` text. Where Rust compares two `Debug` texts (`Stats` in
`the_default_options_match_to_heap_with`), the port compares the values with the derived `Eq`,
which checks the same fields.

### Writing one field of an enum payload in place

Rust edits a call's `suspends` with `let Stmt::Let { value: Value::Call { suspends, .. }, .. } =
&mut f.stmts[call] else { unreachable!() }; *suspends = true`. Blood has no `mut` pattern binding.
Workaround: `Function.take_stmt`, a `match move` that rebuilds the statement with the field
changed, and `Function.set_stmt`.

### A stub can live in another package's namespace

The Core API these tests need (`emela.core.monomorphize_from`) is ported on another branch. A file
of the `emela.lir` package can declare `namespace emela.core` and define the function there, so the
tests call it by its final name and the stub file (`emela/lir/tests/zz_stubs_b.blood`) is deleted
without touching a call site. Not a defect; noted because it was not obvious that Blood allows it.

## Refactoring pass (end of M1)

### A contract may call only total functions

```blood
pub fn reduction(before: Expr, after: Expr) -> Expr ensures { r => size(r) < size(before) } { .. }
// rejected totality_violation: a definition held to totality returns on some path (reduction)
```

`size` is recursive, so it is not total; `Map.contains` is refused the same way, and so is `==` on a
recursive enum (`t.ty(TypeId.INT) == Type.Int`). The message names the function carrying the contract,
not the call in the clause, which makes the cause hard to find. Workaround: contracts use comparisons,
arithmetic, `is` patterns and small total helpers (`TypeTable.has_fixed_types` writes
`t.ty(TypeId.INT) is .Int`); the size checks stay `assert`s.

### `priv` is per file, and a miss is `unbound_name`

A `priv fn` in `opt/reduce/iota.blood` is not visible from `opt/reduce/cse.blood`, nor from a child
namespace, and the error is `unbound_name`, not a privacy error. Workaround: the shared helper is `pub`
(`emela.core.opt.reduce.type_into`).

### A guard on a nested `match move` pattern keeps the bindings as views

`match move call { .Call { callee: .Direct { f, ty_args }, .. } if .. => .. }` is refused with
`view_escapes` when `ty_args` is moved out; a nested `let .. else` too. Workaround: two `let .. else`
steps, one per level.

## Blood 0.0.21

### Writing to a field while a view through a `view` field is live

```blood
priv struct P { m: view M, out: str }
priv fn P.show(mut p: P, i: u64) {
    match p.m.ty(i) {          // M.ty(m: M, i: u64) -> view Ty from { m }
        .Fn(f) => {
            p.out.push("fn")   // refused
            if f.fails { p.out.push(" fails") }
        }
        _ => ()
    }
}
// unsupported ownership: BIR ownership rule LenderKilled: lender was overwritten or dropped while
// a loan was live
```

Accepted by 0.0.19. The view borrows what `p.m` points at, not `p`, so writing `p.out` cannot
invalidate it, but 0.0.21 counts the write as killing the lender. Workaround: build the text from
the view first and write it once after the `match` (`emela.core.ir.dump.Printer.expr`, `.Lambda`).

### Moving a child out of an enum cell copies the child

```blood
pub enum E {
    Lit(i64)
    Let { var: u32, value: E, body: E }
}

pub fn peel(move e: E) -> u64 {
    let n: u64 = 0
    loop {
        match move e {
            .Let { body, .. } => {
                n += 1
                e = body
            }
            _ => break
        }
    }
    n
}
// 1,000 lets: 15 ms; 2,000: 64 ms; 4,000: 238 ms
```

Each `match move` (or `let .Let { .. } = move old else`) that moves `body` out costs as much as
the size of `body`, so taking a chain apart one node at a time is quadratic. Building the same
chain (`e = E.Let { .., body: move e }`) and reading it through a `view` are linear. A first
`Expr.take_lets` that took a `let` chain apart this way spent 92% of a 1,000-`let` wasm build
(6.7 s; the oracle takes 0.8 s; the recursive passes it replaced, which rebuild every node
through `Expr.for_each_child_mut`, took 7.2 s). Workaround: `Expr.take_lets` reads the chain
through a view and copies each value and the innermost body once (0.6 s).

### A closure passed to a method of the loop's view cursor

```blood
loop (cur: view Expr = e) {
    match cur {
        .Let { value, body, .. } => {
            count += size(value)
            continue(body)
        }
        _ => {
            cur.for_each_child { c => count += size_child(c) }   // live_view / view_escapes on `body`
            break
        }
    }
}
```

The closure in the `_` arm makes the checker report the `continue(body)` of the other arm. A
plain call in its place (`count += size_children(cur)`) is accepted. Workaround: a `priv` helper
that takes the node and calls `for_each_child` (`emela.core.opt.reduce.subst.size_children`).

### `.clone()` of a view bound by `_` or by a catch-all pattern is still a view

In the loop above, `_ => { tail = cur.clone(); break }` and `other => { tail = other.clone() }` are
refused (`expected emela.core.Expr, found view emela.core.Expr`), and so is a `let tail: Expr =
loop (cur: view Expr = e) { .. break .. }` whose value is a clone. A field bound by the same
`match` (`value.clone()`) is owned. Workaround: a helper whose parameter borrows and returns
`e.clone()` (`emela.core.copy_of`).
