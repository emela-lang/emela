# Blood friction: driver (oracle comparison of build, run and test)

## A package that declares `ffi` needs `allow_ffi: true` on every `Dep` that names it

`emela.codegen_js` declares `ffi: Ffi { symbols: [...] }` for `std.test.TrapChild` in its own
tests. A package depending on it with a plain `Dep { name: "emela.codegen_js" }` (in `deps` or
`test_deps`) makes `blood load .` refuse the dependency's test, not the dependent:

```
[check] rejected service_wiring: cannot provide `std.test.TrapChild`: package does not declare
capability `.Ffi` (emela.codegen_js.tests.run....) at emela/codegen_js/tests/run_tests.blood:1178:5
```

The hint talks about the dependency's own manifest, which already has the declaration. Workaround:
`Dep { name: "emela.codegen_js", allow_ffi: true }` in `emela/driver/package.blood` (the form
`pkg/ui/app` uses).
