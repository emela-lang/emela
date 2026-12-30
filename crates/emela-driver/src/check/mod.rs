//! What checking a program leaves: the analysis, the checked program and its `@test`
//! functions, the lints, and the checks of attributes and of `@external` in dependencies.

pub(crate) mod analysis;
pub(crate) mod attributes;
pub(crate) mod bundled;
pub(crate) mod external;
pub(crate) mod lints;
pub(crate) mod program;
pub(crate) mod test_fns;
