//! Diagnostic codes: `E` plus four digits (`W` plus four digits for warnings). A number is never
//! reused once assigned.
//!
//! The first digit names the stage and the second the subject (spec `[diag.bands]`): E1xxx
//! lexing and parsing, E2xxx modules, names and projects, E3xxx types, E4xxx effects, E5xxx
//! external functions and targets, E9xxx tools. A code names one kind of mistake, so one
//! constant here may cover several forms that the message tells apart. The table lives in
//! appendix A of the spec (`[diag.list]`); this is a copy. E1xxx codes are owned by
//! emela-syntax's `DiagnosticCode`, except `MISPLACED_TYPE_PARAMS`, which the type checker shares.

use emela_syntax::DiagnosticCode;

// E12xx: syntax of declarations
/// Type parameters where they cannot be written: an operation of a user-defined effect
/// (spec 8.1) or an inner handler (spec 8.4). The parser reports those on a local fn with the
/// same code.
pub const MISPLACED_TYPE_PARAMS: &str = DiagnosticCode::MisplacedTypeParams.as_str();

// E20xx: files and modules
/// A file name or a directory name does not form a module name.
pub const NOT_A_MODULE_NAME: &str = "E2001";
pub const RESERVED_MODULE_NAME: &str = "E2002";
pub const DUPLICATE_MODULE: &str = "E2003";
pub const UNDEFINED_MODULE: &str = "E2004";
pub const IMPORT_CYCLE: &str = "E2005";
pub const OUTSIDE_SOURCE_ROOT: &str = "E2006";
pub const ENTRY_NOT_FOUND: &str = "E2007";
pub const ENTRY_NOT_MODULE: &str = "E2008";
pub const ENTRY_WITHOUT_MAIN: &str = "E2009";
/// A module of the source root imports a module of the test root or a `[dev-dependencies]` Pome
/// (spec 4.7, 13.1).
pub const TEST_ONLY_MODULE: &str = "E2010";

// E21xx: name resolution
pub const UNDEFINED_NAME: &str = "E2101";
pub const UNDEFINED_MEMBER: &str = "E2102";
pub const DUPLICATE_DEFINITION: &str = "E2103";
pub const PRIVATE_ITEM: &str = "E2104";
/// An opaque type is constructed, matched or accessed outside its defining module (spec 4.4).
pub const OPAQUE_OUTSIDE_MODULE: &str = "E2105";
pub const WRONG_KIND_OF_NAME: &str = "E2106";
pub const AMBIGUOUS_NAME: &str = "E2107";
pub const SELF_OUTSIDE: &str = "E2108";
pub const DUPLICATE_BINDING: &str = "E2109";
pub const EFFECT_AS_TYPE: &str = "E2110";
pub const INVALID_UPDATE_TARGET: &str = "E2111";
pub const POSITIONAL_IN_UPDATE: &str = "E2112";
pub const CONST_CYCLE: &str = "E2113";
/// A variant written unqualified or qualified by its module, whose name is a variant of two or
/// more enums of that module (`[module.resolution]`).
pub const AMBIGUOUS_VARIANT: &str = "E2114";
/// A name of the bundled std by its old name, or Deferred, which Queue replaces (`[task.group]`,
/// `[task.queue]`).
pub const RENAMED_IN_STD: &str = "E2115";
pub const SHADOWED_BY_TYPE_PARAM: &str = "W2101";
pub const SHADOWS_PRELUDE: &str = "W2102";

// E22xx: definitions restricted to the bundled core or to tests
pub const INTRINSIC_OUTSIDE_CORE: &str = "E2201";
pub const MISPLACED_INTRINSIC: &str = "E2202";
pub const INVALID_TEST: &str = "E2203";
pub const TEST_FN_OUTSIDE_TESTS: &str = "E2204";
// E2205 and E2206 were of the removed attribute `@internal`. A code is not reused (`[diag.bands]`).

// E23xx: `Pome.toml` and dependencies
pub const NO_PROJECT_FILE: &str = "E2301";
pub const UNKNOWN_BUILD_TARGET: &str = "E2302";
/// `@external` in a dependency that `[external] allow` does not allow (spec 4.7, chapter 12).
pub const EXTERNAL_IN_DEPENDENCY: &str = "E2303";
/// A dependency needs a newer compiler (`[pome].emela`, spec 4.7).
pub const NEWER_COMPILER_NEEDED: &str = "E2304";
/// A root name of a dependency that cannot be a module name (spec 4.7).
pub const INVALID_ROOT_NAME: &str = "E2305";
/// The dependencies of `Pome.toml` cannot be used: no lock, or not in the cache for the language
/// server (spec 4.7).
pub const DEPENDENCIES_NOT_READY: &str = "E2306";
/// A dependency whose `[pome].targets` does not include the build target (spec 4.7).
pub const UNSUPPORTED_TARGET: &str = "E2307";
/// The same Pome in both `[dependencies]` and `[dev-dependencies]` (spec 4.7).
pub const DEPENDENCY_IN_BOTH: &str = "E2308";
/// A dependency written for an older minor version of the compiler (`[pome].emela`, spec 4.7).
pub const OLDER_COMPILER_DEPENDENCY: &str = "W2301";
/// A Pome in `[external] allow` that is not depended on (spec 4.7).
pub const UNUSED_EXTERNAL_ALLOW: &str = "W2302";
/// `[pome].license` is not a string or not an SPDX license expression (spec `[pome.manifest]`).
pub const LICENSE_NOT_AN_EXPRESSION: &str = "W2303";
/// An experimental feature named in `[experimental]` or by a flag `--experimental-<name>` is
/// unknown, stable or removed (spec `[intro.experimental]`).
pub const UNKNOWN_EXPERIMENTAL_FEATURE: &str = "W2304";
/// A value of `[experimental]` is not a boolean (spec `[pome.manifest]`).
pub const EXPERIMENTAL_NOT_A_BOOLEAN: &str = "W2305";

// E30xx: types in general
pub const TYPE_MISMATCH: &str = "E3001";
pub const INFINITE_TYPE: &str = "E3002";
pub const NOT_NUMERIC: &str = "E3003";
pub const INT_LITERAL_OUT_OF_RANGE: &str = "E3004";
pub const FIELD_ON_UNKNOWN_TYPE: &str = "E3005";
pub const MISSING_PARAM_TYPE: &str = "E3006";
pub const SET_ARG_MISMATCH: &str = "E3007";
pub const SET_AS_TYPE: &str = "E3008";
/// `[dyn.error]`: the entry's `main` returns a type other than `()`, `ExitCode` and Never.
pub const MAIN_VALUE_DISCARDED: &str = "W3001";
/// `[fn.decl]`: a type parameter of a fn does not appear in the type of the fn.
pub const UNUSED_TYPE_PARAM: &str = "W3002";
/// A lint (`[module.pub-signature]`): a top-level `pub fn` with a body omits its return type, or
/// its uses clause when the inferred R is not empty.
pub const OMITTED_ANNOTATIONS: &str = "W3003";

// E31xx: calls and patterns
/// The wrong number of type arguments, arguments, fields of a constructor pattern, or
/// parameters of an fn in an impl or an operation of a handler.
pub const WRONG_COUNT: &str = "E3101";
pub const NON_EXHAUSTIVE_MATCH: &str = "E3102";
pub const UNKNOWN_LABEL: &str = "E3103";
pub const DUPLICATE_ARG: &str = "E3104";
pub const MISSING_PATTERN_FIELDS: &str = "E3105";
pub const NO_FIELD: &str = "E3106";
pub const NO_FIELDS: &str = "E3107";
pub const REFUTABLE_BINDING: &str = "E3108";
pub const FN_NAMED_LIKE_FIELD: &str = "E3109";
pub const AMBIGUOUS_METHOD: &str = "E3110";
/// A call to the name of a loop expression that is not in tail position of its body (`[fn.loop]`).
pub const LOOP_CALL_NOT_TAIL: &str = "E3111";
/// The name of a loop expression written as a value (`[fn.loop]`).
pub const LOOP_AS_VALUE: &str = "E3112";
/// `break` outside a `for` (`[fn.loop]`).
pub const BREAK_OUTSIDE_FOR: &str = "E3113";
pub const UNREACHABLE_MATCH_ARM: &str = "W3101";
/// A lint (`[fn.loop]`): a call of a fn to itself that looks like a tail call, inside the target of
/// an `escape` or the body of a `with`.
pub const SELF_CALL_NOT_GUARANTEED: &str = "W3102";

// E32xx: error types (E)
/// The E of a body or of a function value is not included in the declared or expected E
/// (spec 7.4, 9.4).
pub const UNDECLARED_ERRORS: &str = "E3201";
pub const NOT_AN_ERROR: &str = "E3202";
pub const INVALID_ESCAPE_ARM: &str = "E3203";
/// The operand of postfix `!` is not an Option, a Result or Never (Experimental
/// `option-error-operators`).
pub const DIVERT_OPERAND: &str = "E3204";
/// The operand of postfix `?` does not have `Option.Missing` in its E.
pub const REJOIN_NOTHING: &str = "E3205";
// E3206 and E3207 are retired with postfix `!` on a Bool; their numbers are not reused
// (`[diag.list]`).
pub const UNRAISED_ERROR: &str = "W3201";
/// `Option.Missing` in the E of a public declaration.
pub const PUBLIC_ABSENCE: &str = "W3203";

// E33xx: traits, impls and derive
pub const INCOMPLETE_IMPL: &str = "E3301";
pub const NOT_IMPLEMENTED: &str = "E3302";
/// Found by name resolution, which sees the names in the head.
pub const IMPL_HEAD: &str = "E3303";
pub const SUPERTRAIT_CYCLE: &str = "E3304";
pub const DUPLICATE_IMPL: &str = "E3305";
pub const ORPHAN_IMPL: &str = "E3306";
pub const AMBIGUOUS_SELF: &str = "E3307";
pub const OPAQUE_DERIVE: &str = "E3308";
pub const DUPLICATE_KEY: &str = "E3309";
pub const MISPLACED_KEY_TAG: &str = "E3310";
pub const OBJECT_KEY_FORM: &str = "E3311";
pub const AUTO_TRAIT_IMPL: &str = "E3312";
pub const UNUSED_DERIVE: &str = "W3301";

// E40xx: declarations of effects and handlers
pub const MISSING_HANDLER_OPS: &str = "E4001";
pub const DUPLICATE_HANDLER_OP: &str = "E4002";
/// A handler for something a handler cannot implement: a host effect, External, a built-in
/// effect, or a label (`[effect.host]`, spec 8.9).
pub const UNIMPLEMENTABLE_BY_HANDLER: &str = "E4003";
pub const HANDLER_CTOR_OUTSIDE_INIT: &str = "E4005";
pub const MISSING_INIT: &str = "E4006";
pub const RELEASE_FAILS: &str = "E4007";
pub const MISSING_EFFECT_TYPE_ARGS: &str = "E4008";
pub const EFFECT_PARAM_NOT_TYPE: &str = "E4009";
pub const EFFECT_WITHOUT_OPS: &str = "E4010";
pub const INNER_HANDLER_MISMATCH: &str = "E4011";
/// An effect, or the name of an operation or a handler member, repeated across the effects
/// after the `:` of a handler (`[effect.handler]`).
pub const REPEATED_IN_HANDLER_HEAD: &str = "E4012";
pub const UNUSED_HANDLER_PARAM: &str = "E4013";
/// `[effect.handler]`: the name of a handler written for its value inside its own init, as a
/// constructor or a record update.
pub const HANDLER_NAME_AS_VALUE: &str = "E4014";
/// `[effect.handler]`: a constructor pattern that names a handler.
pub const HANDLER_NAME_PATTERN: &str = "E4015";
/// Yield in the R of a release (`[effect.handler]`).
pub const RELEASE_YIELDS: &str = "E4016";
/// `[effect.handler]`: an implementation of an operation written `suspend fn`, with or without the
/// parameter `resume`.
pub const SUSPEND_IMPL: &str = "E4017";
/// `[effect.dyn-handler]`: `provide` outside a provide position of a `dyn handler`.
pub const MISPLACED_PROVIDE: &str = "E4018";
/// `[effect.dyn-handler]`: a provide position without `provide` and not of type Never.
pub const MISSING_PROVIDE: &str = "E4019";
/// `[effect.dyn-handler]`: a second `release` in `provide`.
pub const SECOND_RELEASE: &str = "E4020";
/// `[effect.handler]`: an effect used by name in an operation of a static handler or in an inner
/// handler.
pub const HANDLER_USES_BY_NAME: &str = "W4003";
/// `[effect.handler]`: a deprecated form of the declaration of a handler or a handler member.
pub const DEPRECATED_HANDLER: &str = "W4004";
/// `[effect.handler]`: a handler member opened as an expression in an init, which is deprecated.
pub const MEMBER_IN_INIT: &str = "W4005";

// E41xx: with, layers and handler members
pub const HANDLER_CYCLE: &str = "E4101";
pub const DUPLICATE_LAYER_EFFECT: &str = "E4102";
pub const LAYER_CYCLE: &str = "E4103";
/// Arguments of an init missing or not expected (spec 8.4).
pub const INIT_ARGS_MISMATCH: &str = "E4104";
pub const MEMBER_ITEM_FORM: &str = "E4105";
pub const MEMBER_OUTSIDE_INIT: &str = "E4106";
pub const HANDLER_ARGS_UNKNOWN: &str = "E4107";
/// `[effect.with]`: an item of a with or a layer, or the right of `by`, without the parentheses
/// it has to have.
pub const ITEM_WITHOUT_PARENS: &str = "E4108";
/// `[effect.with]`: an item without a name that provides an effect with type parameters, until the
/// minor version that makes it an error.
pub const GENERIC_EFFECT_PROVIDED: &str = "W4102";
/// `[effect.state]`: an item that opens a test handler of std without the capabilities of its
/// states, until the minor version in which it takes them.
pub const TEST_HANDLER_WITHOUT_STATES: &str = "W4103";

// E42xx: effect labels and the items `X by S`
pub const LABEL_BASE: &str = "E4201";
// E4202 is retired (`[diag.list]`): an effect that is not a label, in an item of a `with`.
pub const SOURCE_MISMATCH: &str = "E4203";
pub const PROVIDED_TWICE: &str = "E4204";
pub const UNUSED_PROVIDER: &str = "W4201";

// E43xx: R, Immediate, Pure and suspension
/// The R of a body or of a function value is not included in the R that the declaration,
/// the context or the expected function type allows (spec 8.3, 9.3).
pub const UNDECLARED_EFFECTS: &str = "E4301";
pub const NOT_IMMEDIATE: &str = "E4302";
pub const SUSPENDING_FN_OP: &str = "E4303";
pub const SET_CONSTRAINT_ON_NON_EFFECT: &str = "E4304";
/// `[effect.decl]`: the name of an effect with type parameters, which is to be used only through
/// capabilities and labels, until the minor version that makes it an error.
pub const GENERIC_EFFECT_BY_NAME: &str = "W4301";

// E44xx: capabilities
pub const UNKNOWN_OPERATION: &str = "E4401";
pub const USE_HOST_EFFECT: &str = "E4402";
pub const MISSING_CAPABILITY_EFFECTS: &str = "E4403";
pub const EFFECT_ALIAS_MISUSE: &str = "E4404";
pub const CAPABILITY_LEAK: &str = "E4405";
pub const CAPABILITY_IN_OP_RESULT: &str = "E4406";
pub const BOUND_TYPE_OUTSIDE_HANDLER: &str = "E4407";
pub const CAPABILITY_ON_SET: &str = "E4408";
/// The operation `join` of Tasks called through a capability (`[task.group]`).
pub const JOIN_THROUGH_CAPABILITY: &str = "E4409";
/// `[effect.use]`: `use E` is a type and cannot be written as an expression.
pub const USE_EXPRESSION: &str = "E4410";
/// `[error.decl]`: the type of a field of an error holds a capability.
pub const CAPABILITY_IN_ERROR: &str = "E4411";

// E50xx: `@external`
pub const MISSING_EXTERNAL_TARGET: &str = "E5001";
pub const EXTERNAL_USES: &str = "E5002";
// E5003 (the R of a callback) and E5004 (`@borrowed` in a wrong position) are retired. Their numbers
// are not reused (`[diag]`).
/// `[ext.boundary]`, `[ext.decl]`: a type in the declaration of an external function, or given to a
/// type parameter of one, that is not a boundary type.
pub const NOT_BOUNDARY_EXTERNAL: &str = "E5006";
/// `[ext.decl]`: `uses {}` on an external function that is not a `suspend fn`, until the minor
/// version after the one that adds `Io`.
pub const EXTERNAL_USES_NOTHING: &str = "W5001";
// W5002 (`@borrowed` on a parameter of a pure fn) is retired. Its number is not reused (`[diag]`).

// E51xx: `@export` and `@entry`
pub const NOT_BOUNDARY_EXPORT: &str = "E5101";
pub const EXPORT_OUTSIDE_ENTRY: &str = "E5102";
pub const DUPLICATE_EXPORT: &str = "E5103";
pub const NOT_ENTRY_ADAPTER: &str = "E5104";
pub const ENTRY_MISMATCH: &str = "E5105";
/// `[lib.http-service]`: an fn with `@entry(Http.serve)`, until the minor version in which it takes
/// the capability of its background.
pub const SERVE_WITHOUT_BACKGROUND: &str = "W5101";

// E52xx: restrictions of a build target
// E5201 (a callback on the native target) is retired. Its number is not reused (`[diag]`).
pub const SUSPENDING_EXPORT: &str = "E5202";
pub const HTTP_SERVICE_ON_C: &str = "E5203";
pub const BOUNDARY_TYPE_ON_C: &str = "E5204";

// E90xx: input and output
pub const PATH_NOT_FOUND: &str = "E9001";
pub const CANNOT_READ: &str = "E9002";
pub const CANNOT_WRITE_OUTPUT: &str = "E9003";

// E91xx: external tools
/// An external tool (the JS host, cc, wasmtime, the profiler) is not found, cannot be started,
/// or is too old (`[cmd.build]`, `[target.native.cc]`, `[target.wasm.run]`, `[cmd.profile]`).
pub const TOOL_UNAVAILABLE: &str = "E9101";
pub const INVALID_JS_OUTPUT: &str = "E9102";
pub const CC_FAILED: &str = "E9103";
/// The profiler of `--profile` started but failed, or may not sample the program
/// (`[cmd.profile]`).
pub const PROFILER_FAILED: &str = "E9104";
// W9101 (`EMELA_NODE` was read to choose the JS host) is retired. Its number is not reused
// (`[diag]`).
