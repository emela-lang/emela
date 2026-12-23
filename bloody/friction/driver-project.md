# Blood friction: driver, project

What got in the way while porting `crates/emela-driver/src/project/` and its integration tests.

## A skipped test is still checked

```blood
@skip("pending: needs run")
test "t" {
    assert emela.driver.run(1) == 2   // load refused: unbound_name
}
```

A test that calls a function nobody has ported yet cannot keep its full body. Workaround: the
calls of `run` in `tests/project/library_project_tests.blood` are comments marked
`// pending: run`, with the rest of the body live.

## A parameter named like a root namespace hides it

```blood
priv fn check_compiler_version(pome: DependencyPome, emela: str) -> Option<Diagnostic> {
    .Some(Diagnostic.error("..").with_code(emela.driver.code.NEWER_COMPILER_NEEDED))
    // unknown_field: no `driver` field on this type
}
```

`emela.driver.code.X` resolves `emela` to the parameter. Workaround: the parameter is `wanted`.

## `[T]` has no `contains`

`fn f(own: [str], name: str) -> bool { own.contains(name) }` is `dot_call: no method .contains
on [str]`; `Vec<str>` has it. Workaround: the parameter is a `Vec<str>`.

## `catch` cannot bind a typed name

`f() catch { d: Diagnostic => .. }` is a syntax error. Workaround: destructure
(`Diagnostic { code, message, .. } => ..`) or bind everything (`e => ..`).
