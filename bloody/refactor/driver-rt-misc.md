# Refactoring ideas: driver integration tests (runtime, stdlib, targets)

Places in `tests/runtime/task_tests.blood`, `tests/stdlib/{file_system,tcp}_tests.blood` and
`tests/targets/{backends,http_service,suspend_parity}_tests.blood` where a Blood feature Rust lacks
would make the code clearer. None of them is done yet.

- One service for "a project in memory, built into a temporary directory": every file repeats
  `TempDir.with_prefix` + `MemoryFiles.new([("app/Pome.toml", ""), ("app/src/main.emel", main)])`
  + `provide { ProgramSettings.Unset, FileSystem.Memory(..), Backend.Js }` + `Input.resolve("app")`.
  A layer `TestProject(main)` providing `FileSystem` and the out dir (and closing the temp dir on
  release) would leave each helper with only the `run`/`r#test` call and its assertions.
- `std.sys.MemFs` for the out dir: the JS output is written to a real temp dir only because node
  must read it; the build-only tests (`no_serve_mjs_without_a_service`, `spec_examples_check`)
  could write into `std.sys.MemFs` and drop the temp dir.
- The servers (`HttpServer`, `HttpServed`, `TcpChild`) are linear because they hold a
  `std.sys.IoChild`; Rust stops them in `Drop`. A `linear` wrapper with a `stop` consumer, as here,
  already makes "every started server is stopped" a checked rule; a shared `tests/common` module
  could hold one `NodeChild` type instead of three.
- The exit code of a run is an `i32` that is one of 0, 1, 101, 130 or 141 in these tests: a refined
  `type ExitCode = i32 where ..` (or an enum with `Other(i32)`) would name what each assertion
  expects (`.Interrupted` instead of `130`).
- The ports line of `TCP_SERVERS` is split by spaces and indexed: `@derive(std.Json)` on a
  `Ports { echo, hello, split, early, watch, refused }` struct would name each port.
