# Blood friction: emela/playground

What got in the way while porting `crates/emela-playground` to Blood v0.0.21 and building it for
the browser. Each entry has a minimal example and the workaround used. Newest last.

## A function cannot provide a layer whose needs an outer `provide` already meets

```blood
pub fn compile(source: str) -> str {
    provide { std.sys.MemFs } {
        provide { emela.driver.Backend.Js } {      // Backend.Js needs { std.sys.Fs }
            emela.driver.Backend.emit(program, analysis)
        }
    }
}
// rejected service_wiring: cannot provide layer `emela.driver.Backend.Js` in a non-entry
// function without holding its service: declare `needs { emela.driver.Backend }`
```

A layer's capability cost is that of everything it needs, whatever layer meets the need, so a
pure `std.sys.MemFs` around it does not count. Workaround: the body of `Backend.Js.emit` became
the function `emela.driver.emit_js(module, analysis) needs { std.sys.Fs }`, which the playground
calls under `provide { std.sys.MemFs }` (calling a function that needs a service is allowed where
providing a layer is not).

## Reassigning a `std.json.Cursor` to a cursor into the same text

```blood
let c = std.json.Cursor.new(json)
for key in path {
    c = c.field(key)?      // LenderKilled: lender was overwritten or dropped while a loan was live
}
```

The cursor that `field` returns is counted as a loan of `c` itself. Workaround (the
tests' `get`): recurse on the raw text of each member (`std.text.from_utf8_slice(c.raw()?)`).

## A `main` stops building once another package depends on its package

`emela/playground` had `oracle/main.blood` (`pub fn main() -> u8 needs { std.sys.Stdio }`, using
`std.json.decode<str>`), and `blood build emela.playground.oracle.main` built. Adding any package
that depends on `emela.playground`, even one with no code:

```blood
Package {
    name: "zzz_web"
    deps: [Dep { name: "emela.playground", caps: [.Stdio] }]
}
```

makes the same build fail with `[solve] unsupported generics (emela.playground:...main) (in
.../main.blood:5:1)` and nothing more; `blood check` of the file stays clean and `blood test` of
the package still runs. The caps of the `Dep` do not matter. Workaround: the comparison driver is
the package `emela/playground_oracle`, which nothing depends on.

## `wasm32-unknown-unknown`: the module imports `fchmod`

`blood build emela/playground_wasm --dev --emit cdylib --target wasm32-unknown-unknown` fails at
the link once an export uses `std.hot`'s handle registry (`try_box_take` / `box_put` for the
`LspSession` handle):

```
rust-lld: error: .blood/store-main/k2-objects/o2e2d84ce8fc2....o: undefined symbol: fchmod
```

That std object holds `std.hot`'s functions and `std.os.fchmod` side by side, and the linker
needs every symbol of an object it pulls in. Workaround: `ld_flags: ["--allow-undefined"]`, so
the module imports `env.fchmod`, and `emela_playground.js` provides one that throws (it is never
called).

## `Link` has no field for Wasm

`Ffi` has `common`, `macos`, `linux` and `windows`. `--allow-undefined` in `common` reaches the
native linker too (`clang: error: unknown argument: '--allow-undefined'`), so every native build
and test of the package fails. Workaround: the exports live in `emela/playground_wasm`, a package
of their own that has no tests; `crates/emela-playground/smoke.mjs` is its test.

## Toolchain for the browser build

- Apple's Clang has no wasm32 backend; `BLOOD_CC` must name another Clang (Homebrew LLVM, or
  nix's `clang-21` here).
- A release build always uses ThinLTO, and the bitcode needs a `wasm-ld` that reads Blood's
  LLVM 23 (`--lto off` is refused for Wasm). With rustup's `rust-lld` (LLD 19) as `BLOOD_WASM_LD`
  it fails with `Unknown attribute kind (102)`. A `--dev` build links objects and works with it;
  `build.sh` builds `--dev` by default.
- `blood build emela/playground --emit ir` wants an `entry:` even when the target is a cdylib.
