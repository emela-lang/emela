//! Tests of the LIR optimisation passes (`emela_lir::opt`).

mod array_loops;
mod borrow_call;
mod cell_fields;
mod closure_sra;
mod dce;
mod devirt;
mod drop_spec;
mod field_reads;
mod frame_prune;
mod multi_return;
mod rc_borrow;
mod rc_join;
mod reuse;
mod sra;
mod sra_records;
mod tail_suspend;
