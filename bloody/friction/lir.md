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
