# Blood friction: driver

What got in the way while porting `crates/emela-driver` to `emela/driver` on Blood v0.0.19. Each
entry has a minimal example and the workaround used. Newest last.

## Trait methods cannot declare `needs`

```blood
pub trait Backend<P> {
    fn emit(mut s: Self, program: P) -> Result<str, Vec<str>> needs { std.sys.Fs };
}
```

is refused (`old_syntax: trait method emit cannot declare needs; traits are strictly pure`). The
Rust `Backend<P>` trait writes and reads files and runs tools. Workaround: `Backend` is a service
over `emela.core.Module` (the only program the Rust code instantiates it with), and each backend is
a layer. `Frontend<P>` stays a trait: parsing and checking are pure.

## A trait's type parameter is not inferred from the impl at the call

```blood
pub fn check<F: Frontend<P>, P>(input: Input, mut frontend: F) -> Analyzed<P> needs { FileSystem }
let out = check(input, mut frontend)          // type_mismatch: `Analyzed<?0>` is still open
```

Workaround: annotate the binding (`let out: Analyzed<TypedProgram> = check(..)`).

## A `fails` row cannot name a `Vec`

`fn emit(..) -> BuildOutput fails { Vec<Diagnostic> }` is a syntax error. Workaround: return
`Result<BuildOutput, Vec<Diagnostic>>` as the Rust code does.

## No mutable globals

The Rust `ParseOnly` keeps the trees of the bundled core in a process-wide `Mutex<BTreeMap>`, so the
language server does not parse the core again after each edit. Blood has no mutable globals.
Workaround: none yet; every check parses the core again.
