//! Running programs through the `emela run` and `emela test` paths.

mod generators;
#[path = "../../../emela-codegen-js/tests/scheduled.rs"]
mod scheduled;
mod suspend;

mod markup;
mod run;
mod task;
mod test_runner;
mod trait_calls;
