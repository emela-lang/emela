//! The optimisations end to end: each one keeps what a program observes on every target.
//!
//! The run on Bun in `.github/workflows/ci-rust.yml` leaves out this module, except the tests whose
//! names end in `_on_js`. Give a test that runs on JS such a name.

mod borrow_opt;
mod closure_sra;
mod drop_spec;
mod multi_return;
mod opt_diff;
mod prune;
mod record_sra;
mod reuse;
