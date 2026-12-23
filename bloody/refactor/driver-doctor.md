# Refactoring ideas: driver (doctor)

- Done (`needs { std.sys.Env }`; the tests provide `std.sys.Env.Fixed`, and `js_host_in`,
  `wasmtime_program_in` and `cc_command_in` became `js_host()`, `wasmtime_program()` and
  `cc_command()`): the environment was threaded as `env: str -> Option<str>` through every function (Rust's
  `&dyn Fn(&str) -> Option<OsString>`). A layer of `std.sys.Env` built from a `Map` would let the
  functions say `needs { std.sys.Env }` and the tests `provide` the variables, without the extra
  parameter on 15 functions. `js_host_in` and `wasmtime_program_in` (run) take the same parameter,
  so the change spans the three files.
- `ProgramCheck` keeps `status`, `message` and `help` side by side, and `message` is present exactly
  when `status != Ok`. An enum `Outcome { Ok { version }, Missing { message, help }, TooOld { .. },
  Failed { message } }` would make that rule a type, and `doctor_program_result` a plain `match`.
- Done: `DoctorJson` and its printer reproduced serde_json's pretty output by hand; now four
  `@derive(std.Json)` structs (`DoctorReportJson` and the ones it holds) are written with
  `std.json.encode_pretty`, which keeps field order, writes `[]` and `null`, and escapes strings as
  serde_json does (every ASCII byte, non-ASCII text and U+2028 compared with the serde-compatible
  printer before the change).
- `VersionParser` (doctor) and `VersionFormat` (run) are the same idea, a stand-in for Rust's
  `fn(&str) -> Option<Version>`; one enum with `Wasmtime`, `Git` and `Cc` would do for both.
- `doctor_status` takes `Option<Result<Option<DoctorFound>, IoError>>`, which mirrors Rust's
  `Option<&io::Result<Option<Found>>>`; an enum `Probed { NotFound, CannotStart(IoError),
  Started(Option<DoctorFound>) }` would name the three cases.
