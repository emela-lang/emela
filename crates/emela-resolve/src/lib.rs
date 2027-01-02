//! Module loading, imports, name resolution, pub / opaque, and naming-rule checks.
//!
//! Covers spec 2.3 (lexical classes of names) and chapter 4 (modules and visibility). The result
//! is a tree in which every name points to its definition ([`hir`]); type inference sees only
//! this.
//!
//! What needs types or signatures is left to type inference, which has them: matching the labels
//! of named arguments and field patterns, missing and extra fields, field access on opaque types
//! (`email.value`), whether the field names of a partial update belong to its constructor and the
//! base has its type, whether `fail e` gets an error value, whether handlers implement every
//! operation, layer dependencies and duplicates, where impls may be written, and derive and impl
//! duplicates.

mod builtins;
mod diagnostic;
mod dump;
mod generic_effect;
mod graph;
pub mod hir;
mod module_name;
mod naming;
mod resolve;
mod source;
mod suggest;

pub use builtins::{BuiltinKind, BuiltinModules, BuiltinTable, NoBuiltins};
pub use diagnostic::{
    BindIn, DeprecatedForm, Diagnostic, DiagnosticKind, EffectItemHelp, Expected,
    MISPLACED_PROVIDE, NotTail, SECOND_RELEASE, UseRewrite, shown_path,
};
pub use dump::dump_module;
pub use generic_effect::CapabilityExample;
pub use graph::{Import, ImportEdge, ImportGraph, build_import_graph};
pub use module_name::ModuleName;
pub use naming::{NameError, is_type_name, to_type_name};
pub use resolve::{alias_name, implicit_import, imports, resolve, string_attr, string_attr_value};
pub use source::{
    DirEntry, EXTENSION, MemoryFs, ModuleData, ModuleId, ModuleMap, OsFs, Package, PackageId,
    SourceFs, collect_modules, is_source_file,
};
pub use suggest::best_match;

/// The implicitly visible module. It cannot be placed directly under the source root (spec 4.1).
/// Its contents are [`hir::Prelude`].
pub const PRELUDE: &str = "Prelude";

/// The experimental feature of postfix `!` and `?`, `Result` and `Option.Missing`
/// (`[intro.experimental]`), stable since 0.30: its name is still accepted, with W2304.
pub const OPTION_ERROR_OPERATORS: &str = "option-error-operators";

/// The experimental features that the parser reads: `ensure` (`[fn.ensure]`) and
/// `default-arguments` (`[fn.args]`).
pub use emela_syntax::{DEFAULT_ARGUMENTS, ENSURE};

/// The experimental feature of the unsigned integer types (`[intro.experimental]`), stable since
/// 0.30: its name is still accepted, with W2304.
pub const UNSIGNED_INT: &str = "unsigned-int";

/// The namespace of the bundled std modules (`Std.Console`, spec 15.2). `std.emel` and `std/`
/// cannot be placed directly under the source root (spec 4.1).
pub const STD: &str = "Std";

/// The namespace of the bundled modules that only the bundled core and std can import
/// (`Rootstock.Runtime`, `[lib.layers]`). `rootstock.emel` and `rootstock/` cannot be placed
/// directly under the source root (`[module.name]`).
pub const ROOTSTOCK: &str = "Rootstock";
