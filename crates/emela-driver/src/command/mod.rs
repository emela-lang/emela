//! The commands that are not a stage of the pipeline: `emela compiler`, `doctor`, `doc`,
//! `fmt`, `lint --fix` and `new`.

pub(crate) mod compiler;
pub(crate) mod doc;
pub(crate) mod doctor;
pub(crate) mod fmt;
pub(crate) mod lint;
pub(crate) mod new;
