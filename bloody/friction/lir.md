# Blood friction: emela/lir

What got in the way while porting `crates/emela-lir` to Blood v0.0.19. Each entry has a minimal
example and the workaround used. Newest last.

## A struct that holds a view taints what goes into it

```blood
pub struct B { core: view emela.core.Module, f: Vec<str> }
pub fn B.new(core: emela.core.Module) -> B from { core } { B { core, f: [] } }
pub fn B.finish(move b: B) -> Vec<str> { b.f }            // caller: view_escapes
pub fn B.seq(mut b: B, build: (mut B) -> ()) { build(mut b) }

let i = VarId { raw: 3 }
b.seq() { b => b.seq() { b => b.push(.Var(i)) } }         // view_escapes: `b` borrows `i`
```

Moving an owned field out of such a struct is refused at the caller (`from {}` on the result does
not help; `std.mem.take(mut b.f)` with `mut b` does), and a closure passed to one of its methods
from inside another closure is taken to escape into it, even when it only captures a `Copy`
value. The same struct without the view field accepts both. The Rust `FnBuilder` borrows the Core
module, and the tests nest builder closures three deep. Workaround: `FnBuilder` keeps
`repr_of` of every type the Core module has when it is made (`reprs: Vec<Repr>`); while the Rust
builder borrows the module nothing can add a type to it, so the answers are the same.

## A view of a struct's view field dies when the struct is written

```blood
priv struct Printer { f: view Function, out: str }
priv fn Printer.seq(mut p: Printer, id: SeqId) {
    let seq = p.f.seqs[id.index()]
    p.out.push("{")            // LenderKilled: lender was overwritten while a loan was live
    for s in seq.stmts { .. }
}
```

Workaround: the dump's `Printer` holds only the views (`@derive(Copy)`), and the text being
written is a separate `Writer` passed as `mut w`.

## A function cannot return a `mut` view

`pub fn FnBuilder.function_mut(mut b: FnBuilder) -> mut Function from { b } { mut b.f }` is a
syntax error ("mutability goes before the parameter name"). Workaround: no such accessor; the
fields that callers need to change are reached through methods of the owner.

## A test that expects a trap needs FFI in the manifest

```blood
test "mid_rejects_a_flow_module" {
    provide { std.test.TrapChild } {
        std.test.expect_trap_kind(.AssertionFailed, || { let _ = run_mid(mut m, true) })
    }
}
```

`expect_trap_kind` forks a child through `std.test.TrapChild`, an `extern service`; without the
`provide` the call is `service_wiring`, and with it "package does not declare capability `.Ffi`"
(`test_caps` accepts no `Ffi`; only an `ffi: Ffi { .. }` manifest field would). The Rust test is
`#[should_panic]`. Workaround: the test keeps its body and is skipped.

## No thread-local state for a test hook

`opt::observe_mid` registers a closure in a `thread_local!` that `run_mid` calls, so a test can
look at the module where the stage runs without changing the pipeline's signature. Blood has no
global mutable state and cannot store a closure. Workaround: `to_heap_with_options_observed` and
`run_mid_observed` take the observer as a closure parameter; the ordinary entry points pass
`{ _ => }`.

## heap: A parameter shadows the function of the same name

```blood
pub fn visit(f: Function, seq: SeqId, visit: (Option<view Stmt>, Term) -> ()) {
    visit(f, body, visit)        // argument_arity_mismatch: the closure parameter is called
}
```

Rust writes `self::visit` for the recursive call. Workaround: the fully qualified name,
`emela.lir.heap.defects.visit(f, body, visit)`.

## heap: A rest pattern is refused in a positional variant

```blood
match t {
    .Return(_) | .Fail(_) | .Unwind | .Defect(..) => ...   // syntax_error: name every field
}
```

Workaround: `.Defect(_, _)`.

## heap: `test` cannot name a local

`let test = x.let_(..)` is a syntax error (`test` is a keyword; `r#test` names it). Workaround:
another name (`check`).

## heap: A trailing closure in an `if` condition

`if !flags[i] && callees[i].any { g => flags[g] } { .. }` is refused; the closure must be in
parentheses: `callees[i].any({ g => flags[g] })`.

## heap: No `Vec.split_off`, and `Vec.insert` fails

`stack.split_off(i)` (Rust) is `let saved = stack.slice(i, stack.len())` followed by
`stack.truncate(i)`. `Vec.insert(0, x)` declares `fails { NotFound }`, so prepending the
`dup`s of `insert_rc` builds a new vector instead (allocating the statements in the same order as
the Rust code, so the numbering does not change).

## verify: A payload bound from a `for` element is a borrow of it

```blood
let seen: Vec<Const> = []
for key in case.keys {
    match key {
        .Lit(k) => seen.push(k)        // view_escapes: `k` keeps `key`, a `for` element the loop borrows
        .Variant(_) => {}
    }
}
```

The binding is not a copy of the payload here, so moving it into a longer-lived vector is refused.
Workaround: `seen.push(k.clone())`.

## verify: A snapshot check in a test needs the file service wired at the test

`snapshot.check(path, actual)` needs `std.sys.Fs`; the package's `test_caps: [.Fs]` alone is not
enough, the call is refused with `service_wiring`. Workaround: compute the output first, then
`provide { std.sys.Host } { snapshot.check(path, out) }` inside the test (as `emela/fmt` does).

## verify: No imports: every IR name in a test is fully qualified

A test in `namespace emela.lir.tests.verify` does not see `emela.lir.FnBuilder` or
`emela.core.TypeId` by a shorter name (`Module` is `unbound_name`), so each hand-built function
spells out `emela.lir.FnBuilder.new(...)`, `emela.core.TypeId.INT`,
`emela.lir.tests.common.int(1)`. Leading-dot variants (`.Var(x)`, `.Return(.None)`) keep the rest
short. No workaround beyond small local helpers (`call`, `add`, `kinds`).

## verify: A function and a namespace may share a name

Not friction, a confirmation: the root forwarder `emela.lir.verify(m)` and the namespace
`emela.lir.verify` (with `emela.lir.verify.verify`) coexist, as `emela.lir.dump` does.

## from_core: `.clone()` of a returned view is still a view

```blood
pub fn Lower.ty(l: Lower, ty: TypeId) -> view Type from { l } { l.sh.core.ty(ty) }

let t = l.ty(ty).clone()          // `t` still borrows `l`: live_view at the next `mut l` use
let t: Type = l.ty(ty).clone()    // type_mismatch: expected `Type`, found `view Type`
```

`.clone()` on a view clones the reference. Workaround: `l.ty(ty).to_owned()`.

## from_core: A function calling itself inside a closure passes `check` and is refused at link

```blood
priv fn constructed(e: Expr, mut out: Set<EnumId>) {
    e.for_each_child { c => constructed(c, mut out) }   // unsupported link: bad_callback
}
```

`blood check` accepts it; `blood test` refuses every test that reaches it. Workaround: the closure
calls a helper that calls the function (`constructed_child`, `may_suspend_child`; `emela/core`'s
`tail.rename_child` is the same trick).

## from_core: `match try f() {` does not parse

`match try l.expr(e) { .Ok(v) => .. }` is `syntax_error: expected a newline or ';'`.
Workaround: `match (try l.expr(e)) { .. }`.

## from_core: Rust names that are Blood keywords

`fail` (a parameter of the pattern compiler and a saved local), `assert` (`Lower::assert`), `is`
(a local), `test` (locals). Workaround: `fail_to`, `saved_fail`, `assert_`, `is_`, `cond_op`,
`entry`.

## from_core: Payloads of an owned enum matched by `move` stay borrowed

```blood
match move pat {                                   // pat: emela.core.Pat, owned
    .List { elems, rest } => keep(.List(elems, rest))   // view_escapes
    other => keep(.P(other))
}
match move rest {                                  // rest: Option<Pat>, owned
    .Some(r) if elems.is_empty() => keep(.P(r))    // view_escapes
    other => ..
}
match move p {                                     // p: Piece, owned
    .Text(t) | .Op(.Const(.String(t))) => text.push(t)
    .Op(o) => ops.push(o)                          // "a value that is kept must be owned"
}
```

Workarounds: a plain `match` and `.clone()` of what is kept (patterns are small); `let .Some(r) =
rest else { .. }` after testing the guard first (it consumes the owned local); and two `match move`
in a row instead of an alternative pattern nested two levels deep.

## opt-analysis: A `for` does not walk a `view Vec` that `Map.get_view` gives

```blood
let m: Map<SeqId, Vec<VarId>> = Map.new()
if m.get_view(id) is .Some(vars) {
    for v in vars { .. }      // type_mismatch: found `view std.Vec<VarId>`; a `for` walks an array, ...
}
```

Workaround: an index loop (`for i in 0..vars.len() { .. vars[i] .. }`), or `get_cloned` when a
copy is cheap.

## opt-analysis: `Vec.retain` on an element reached through `for x in mut` or `v[i]` is refused

```blood
for seq in mut f.seqs {
    seq.stmts.retain({ s => !dead.contains(s) })   // block_expand: a mut argument that is not a place cannot be expanded yet
}
f.seqs[i].stmts.retain({ s => !dead.contains(s) }) // the same
```

Workaround: collect the kept items into a new `Vec` and assign it (`seq.stmts = kept`).

## opt-analysis: No `Any`, no associated types: a type-erased cache has no direct form

The Rust `opt::analysis` has a trait `Analysis { type Output; const ID; fn analyze }` and a
`Cache` of `Box<dyn Any>` read back with `get::<T>()` (a miss for another type). Blood traits have
no associated types and there is no `Any`. Workaround: a closed enum `Cached` with one variant per
analysis output; `get` returns `Option<view Cached>` and the caller matches the variant it expects
(a value of another variant is the miss). The trait's dispatch is `AnalysisId.analyze(id, m)`.
The Rust cache tests store `u32`/`u64`; the port stores escape sets whose size stands for the
number.

## opt-analysis: A struct cannot keep an optional view beside its mutable state

The Rust escape walk holds `calls: Calls<'a>` where `Calls::Summaries(&'a ParameterSummary)`
borrows the summaries, next to the escaping set it writes. Following `friction/lir.md`, the walk is
split into a `@derive(Copy)` struct of views (`Cx { f, summaries, calls, follow_results }`) and
the written state (`Walk { escaping, aggregates }`) passed as `mut w`; `Calls` lost its payload
and the summaries are always a view (an empty map for the SRA rule, which does not read them).

## opt-analysis: `blood check` does not refuse a `@skip`ped test body; `blood lint` does

A skipped test calling `(0..n).any(..)` (`Range` has no `any`) passed `blood check emela/lir`
and was refused by `blood lint` on the file. Run both.

## opt-heap: `retain` on a `mut` field path is refused

```blood
for seq in mut f.seqs {
    seq.stmts.retain { s => !removed.contains(s) }   // block_expand: a mut argument that is not
}                                                     // a place cannot be expanded yet
f.seqs[i].stmts.retain { s => !removed.contains(s) } // the same
```

An inline closure call whose `mut` receiver is a field path (not a local) is refused. Workaround:
take the vector out, call it on a local, put it back:

```blood
let stmts = std.mem.replace(mut seq.stmts, [])
stmts.retain { s => !removed.contains(s) }
seq.stmts = stmts
```

## opt-heap: `.clone()` of a `view` collection is still a view

```blood
let .Some(after) = live.get_view(s) else { .. }
let keep: Set<VarId> = after.clone()      // type_mismatch: expected Set<VarId>, found view Set<VarId>
let keep: Set<VarId> = after.to_owned()   // ok
```

For an element of a temporary `Vec<str>` the other way round: `t.split("%")[0].to_owned()` is "no
method `.to_owned` on `str`", and passing `t.split("%")[0]` to `push` wants `.clone()`. Workaround:
`.to_owned()` on views of collections; bind the temporary (`let parts = t.split("%")`) and
`.clone()` the element.

## opt-heap: `region` is a keyword

`fn region(..)` in `opt/rc.rs` is an `old_syntax` refusal (`region { .. }` was removed). Workaround:
`r#region`, which keeps the Rust name.

## opt-heap: A `priv` companion is invisible to the sibling test file, with a misleading message

```blood
// rc.blood
priv struct Ctx { .. }
priv fn Ctx.default() -> Ctx { .. }
// rc_tests.blood, same namespace
plan(fx.m, f, Ctx.default())   // trait_impl: no impl of the required trait for `Ctx`
```

The name falls through to `std.Default`, so the message is about a trait, not about visibility.
Workaround: a free `priv fn default_ctx() -> Ctx`, which sibling files of the namespace see.

## opt-heap: `[T]` has no `get_view`

`cases.get_view(0)` on a `[Case]` parameter is "no method `.get_view`" (only `Vec` has it).
Workaround: `if cases.is_empty() { .. }` then `cases[0]`.

## opt-heap: No `f64.total_cmp`

The switch key order compares `Float` keys with Rust's `f64::total_cmp`. Workaround: compare
`total_key(x)` as `u64`: the bits, flipped (`~bits`) for a negative number and with the sign bit
set for a positive one.

## opt-sra: `retain` on a field of a `for x in mut xs` binder is refused

```blood
for seq in mut f.seqs {
    seq.stmts.retain { s => !gone.contains(s) }
    // [access] rejected block_expand: a mut argument that is not a place cannot be expanded yet
}
```

Workaround: collect the kept elements into a new `Vec` and assign it (`seq.stmts = kept`).

## opt-sra: A struct with a `view [T]` field cannot take a `match` binding

```blood
@derive(Copy)
priv struct Construction { id: StmtId, ctor: CtorRef, args: view [Operand] }

match f.stmt(id) {
    .Let { value: .Make { ctor, args }, .. } => {
        let c = Construction { id, ctor, args }    // [check] rejected type_mismatch
    }
    _ => {}
}
```

A `match` binding is a copy, not a view of the matched place, so it does not fit a `view` field
(the Rust struct borrows `&'a [Operand]`). Workaround: the four fields are parameters of
`plan_record`.

## opt-sra: No `&mut` entry of a `Map` to return

Rust's `uses.entry(v).or_default()` hands back `&mut Uses`; a Blood function cannot return a `mut`
view (see `lir.md`). Workaround: `get` returns the entry index from `Map.ensure`, and the caller
changes the entry with `Map.with_value_mut(i) { u => .. }`.

## refactor: A contract clause may not call `std.text.cmp` or take a closure

```blood
pub fn sorted(xs: [str]) -> bool {
    let ok = true
    for i in 1..xs.len() {
        if std.text.cmp(xs[i - 1], xs[i]) != .Less { ok = false }
    }
    ok
}
pub fn n(move xs: Vec<str>) -> Vec<str> ensures { r => sorted(r) } { xs }
// totality_violation: a definition held to totality returns on some path (at the `ensures`)
```

The same with `seen.any({ k => k == x })` in the helper instead of `std.text.cmp`. A helper with
plain loops, early `return`s and index reads over `[u64]` is accepted. The message names the
function with the contract, not the call that breaks totality. Workaround: none for
`switch.normalize_cases` (its key order compares strings); the canonical form stays a documented
postcondition (`refactor/lir.md`).
