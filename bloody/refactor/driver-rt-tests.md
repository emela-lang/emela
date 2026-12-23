# Refactoring ideas: driver (tests of `emela test` and trait calls)

## `Tested` and `Ran` as a sum instead of a report beside the diagnostics

`Tested { analysis, report: Option<TestReport> }` keeps in a comment that the report is `.None`
exactly when the diagnostics have errors or node did not start, and every test unwraps it
(`expect_report`). An enum (`Tested.Ran { analysis, report }` / `Tested.Stopped { analysis }`)
or a `fails { Stopped }` row on `r#test` would state it in the type; the same holds for `Ran`
and `RunOutput`.

## `runs_in_agent` through the `std.sys.Env` service (done)

`runs_in_agent(var: str -> Option<str>)` takes the environment as a closure, which the tests
build by hand for each case (`env_of([("AI_AGENT", "1")], name)`). Reading `std.sys.Env` and
letting a test provide a fixed environment layer would drop the parameter and make the CLI call
site `runs_in_agent()`.

## One helper for "run on every target"

`run_everywhere` (test runner) and `stderr_of` / `failure_of` (trait calls) each loop over the
targets and compare the outputs with the first. Once the C and Wasm backends exist, a single
helper taking the targets and a backend layer per target (`provide { TestBackend.Js }`,
`provide { TestBackend.C }`) would replace the three Rust copies.
