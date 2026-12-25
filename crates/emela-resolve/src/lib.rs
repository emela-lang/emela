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
mod graph;
pub mod hir;
mod module_name;
mod naming;
mod resolve;
mod source;
mod suggest;

pub use builtins::{BuiltinKind, BuiltinModules, BuiltinTable, NoBuiltins};
pub use diagnostic::{
    DeprecatedRewrite, Diagnostic, DiagnosticKind, Expected, NotTail, shown_path,
};
pub use dump::dump_module;
pub use graph::{Import, ImportEdge, ImportGraph, build_import_graph};
pub use module_name::ModuleName;
pub use naming::{NameError, is_type_name, to_type_name};
pub use resolve::{imports, resolve, string_attr, string_attr_value};
pub use source::{
    DirEntry, EXTENSION, MemoryFs, ModuleData, ModuleId, ModuleMap, OsFs, Package, PackageId,
    SourceFs, collect_modules,
};
pub use suggest::best_match;

use smol_str::SmolStr;

/// The implicitly visible module. It cannot be placed directly under the source root (spec 4.1).
/// Its contents are [`hir::Prelude`].
pub const PRELUDE: &str = "Prelude";

/// The experimental feature of postfix `!` and `?` (`[intro.experimental]`). The bundled core
/// declares `Result` and `Option.Missing` for it, and name resolution hides them
/// from the modules that do not enable it ([`ModuleMap::set_features`]).
pub const OPTION_ERROR_OPERATORS: &str = "option-error-operators";

/// The experimental feature of the unsigned integer types (`[intro.experimental]`). The Prelude
/// types `UInt8`, `UInt` and `UInt64`, the bundled core modules of the same names, and the
/// definitions of std that name them are hidden from the modules that do not enable it
/// ([`experimental_feature`]). A value of these types still crosses the boundary of a Pome.
pub const UNSIGNED_INT: &str = "unsigned-int";

/// The experimental feature of the square root of `Float` (`[intro.experimental]`). The name is
/// hidden from modules that do not enable it ([`experimental_feature`]).
pub const FLOAT_MATH: &str = "float-math";

/// The experimental feature of the IEEE bit patterns of `Float` and of binary32 and binary64
/// values in `Std.Bytes` (`[intro.experimental]`). The names are hidden from modules that do
/// not enable it ([`experimental_feature`]).
pub const FLOAT_BITS: &str = "float-bits";

/// The single-segment bundled core modules that only [`UNSIGNED_INT`] provides.
pub const UNSIGNED_INT_MODULES: &[&str] = &["UInt8", "UInt", "UInt64"];

/// The experimental feature that provides the definition `name` of the bundled core, if only one
/// does (`[intro.experimental]`). `owner` is the name of the core module that declares it, or
/// `None` for the built-in Prelude. A module that does not enable the feature does not see it:
/// name resolution, method calls and completion do not find it
/// ([`hir::Program::hides_experimental`]), and the exhaustiveness check does not count it as a
/// variant.
pub fn experimental_feature(owner: Option<&[SmolStr]>, name: &str) -> Option<&'static str> {
    let names: &[(&str, &[&str])] = match owner {
        None => &[
            (OPTION_ERROR_OPERATORS, &["Result", "Ok", "Err"]),
            (UNSIGNED_INT, &["UInt8", "UInt", "UInt64"]),
        ],
        Some([m]) if m == PRELUDE => &[
            (OPTION_ERROR_OPERATORS, &["Result", "Ok", "Err"]),
            (UNSIGNED_INT, &["UInt8", "UInt", "UInt64"]),
        ],
        // Every definition of these modules, whose values can come from another Pome.
        Some([m]) if UNSIGNED_INT_MODULES.contains(&m.as_str()) => return Some(UNSIGNED_INT),
        Some([m]) if m == "Option" => &[(OPTION_ERROR_OPERATORS, &["Missing"])],
        Some([s, m]) if s == STD && m == "Dynamic" => {
            &[(UNSIGNED_INT, &["uint8", "uint", "uint64"])]
        }
        Some([s, m, n]) if s == STD && m == "Dynamic" && n == "Number" => &[(
            UNSIGNED_INT,
            &[
                "from_uint8",
                "from_uint",
                "from_uint64",
                "to_uint8",
                "to_uint",
                "to_uint64",
            ],
        )],
        Some([s, m]) if s == STD && m == "Shape" => &[(UNSIGNED_INT, &["UInt8", "UInt", "UInt64"])],
        Some([m]) if m == "Float" => &[
            (FLOAT_MATH, &["sqrt"]),
            (
                FLOAT_BITS,
                &["to_bits", "from_bits", "to_f32_bits", "from_f32_bits"],
            ),
        ],
        Some([s, m]) if s == STD && m == "Bytes" => &[(
            FLOAT_BITS,
            &[
                "get_f32_le",
                "get_f32_be",
                "get_float_le",
                "get_float_be",
                "from_f32_le",
                "from_f32_be",
                "from_float_le",
                "from_float_be",
                "set_f32_le",
                "set_f32_be",
                "set_float_le",
                "set_float_be",
            ],
        )],
        _ => return None,
    };
    names
        .iter()
        .find(|(_, names)| names.contains(&name))
        .map(|(feature, _)| *feature)
}

/// The namespace of the bundled std modules (`Std.Console`, spec 15.2). `std.emel` and `std/`
/// cannot be placed directly under the source root (spec 4.1).
pub const STD: &str = "Std";
