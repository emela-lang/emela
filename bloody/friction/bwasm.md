# Blood friction: wasm

What got in the way while writing `pkg/bwasm` with Blood v0.0.19. Each entry has a minimal example
and the workaround used. Newest last.

## `\$` is not an escape; `bloody/AGENTS.md` says it is

`"(ref \$type)"` is refused: "`\$` is not an escape: write `$$` for a literal `$`". The porting
notes in `bloody/AGENTS.md` ("`$` in a string literal is interpolation (write `\$`)") give the
wrong spelling. Workaround: `"(ref $$type)"`.

## A `priv fn` is not visible from another namespace of the same package

Test helpers in `namespace wasm` (`priv fn fixture_program()`) cannot be called from a test file
in `namespace bwasm.read`, even with the qualified name `bwasm.fixture_program()`. Workaround: every
test file of the package uses `namespace wasm` and qualifies the reader (`read.parse(..)`).

## A `catch` arm cannot name its binding's type

`catch { e: bwasm.Error => .. }` is a syntax error ("expected `=>`, found `:`"). Workaround:
`catch { e => .. }` when one error type can reach the arm, or `bwasm.Error { offset, message } => ..`.

## `Vec.append_copy` takes a `Vec`, not a slice

`out.append_copy(data[a..b])` is a type mismatch (`expected Vec<u8>, found [u8]`). Workaround:
`std.slice.to_vec(data[a..b])`.

## Closures cannot be kept, so `ConstExpr::new(|sink| ..)` has no counterpart

`wasm-encoder` builds constant expressions and instruction sinks with closures over a sink.
Workaround: `bwasm.Instruction` is an enum, `Sink.instruction(ins)` encodes one, and
`ConstExpr.extended([..])` / the `with_*` builders take values instead of closures.

## Reading files in tests needs `test_caps`

A test that reads a file outside the package (`provide { std.sys.Host } { std.sys.Fs.read(..) }`)
is refused until `package.blood` has `test_caps: [.Fs]`. The checks against real compiler output
ran from an uncommitted test with that line added; the committed tests embed their data as hex.

## `blood check` does not report a `requires` broken by a literal

```blood
priv fn f(bits: u64) requires bits == 32 || bits == 64 { .. }
f(33)   // ok: check; traps with requires_violation only when a test reaches it
```

Workaround: a test must reach the call.

## The type of `try { .Some(x) } catch { .. => .None }` is not inferred from a later use

`let got = try { .Some(read.var_u32(..)?) } catch { e => .None }` is refused with `dot_call: the
leading-dot call .Some has no expected type here`. Workaround: `let got: Option<u32> = ...`.

## `blood check pkg/X` does not check `*_tests.blood`

A test helper that moved a read parameter into a struct (`ComponentExternName { implements, .. }`
with `implements: Option<str>` a read parameter) passed `blood check pkg/bwasm`; `blood test`
then refused the three tests that reach it with `moved_read_param`. Workaround: run `blood test`
on the package before trusting `check`, and clone the parameter (`implements.clone()`).

Fixed in Blood 0.0.21: `blood check <package>` refuses a `moved_read_param` in a helper of a test
file.

## A closure-returning encoder has no counterpart, so the component type encoders take values

`wasm-encoder`'s `ty()`, `defined_type()`, `function()` and `ComponentBuilder::type_defined`
return an encoder that borrows the section until it is used. Blood cannot keep that borrow in a
returned value. Workaround: `bwasm.ComponentDefinedType`, `bwasm.ComponentFuncType` and
`bwasm.Canon` are values handed to one method of the owner (`it.defined_type(def)`,
`b.type_defined(name, def)`), which writes the same bytes.
