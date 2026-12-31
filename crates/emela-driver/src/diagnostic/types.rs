//! Diagnostics of emela-types and of the lowering to Core IR.

use emela_resolve::BindIn;
use emela_resolve::ModuleId;
use emela_resolve::hir::MemberKind;
use emela_types::{
    BoundaryPlace, DiagnosticKind as TypeDiagnosticKind, EffectContext, HandlerBodyPart,
    InnerHandlerMismatch, IoSource, NonBoundary, OpenedThrough, ProvidedInstead, RewrittenLater,
    SetBound, SetKind, SourceMismatchReason, SuspendingCall, Ty, TyCons, TypeError, TypeErrorKind,
    UsedByName,
};
use la_arena::ArenaMap;
use smol_str::SmolStr;

use super::resolve::bind_before_provide;
use super::{Diagnostic, Severity, Span};
use crate::diagnostic::code;
use crate::source::FileId;
use crate::target::Target;

/// The note of the diagnostics of the experimental feature `option-error-operators`
/// (`[intro.experimental]`).
pub(crate) const OPTION_ERROR_OPERATORS_NOTE: &str =
    "experimental feature `option-error-operators`";

/// The note of the diagnostics of the experimental feature `ensure` (`[intro.experimental]`).
pub(crate) const ENSURE_NOTE: &str = "experimental feature `ensure`";

/// The note of the diagnostics of the experimental feature `default-arguments`.
const DEFAULT_ARGUMENTS_NOTE: &str = "experimental feature `default-arguments`";

/// The note of W4301 and W4102 for State.
const TEST_STATE_NOTE: &str = "a State that a test handler of std requires, like `State[List[String]]` of `TestConsole`, is rewritten together with the handler, from the next minor version (W4103)";

/// The help of W4103: how the test handler `handler` of std is opened from the next minor version
/// (`[effect.state]`), and how a state of it is read.
fn test_handler_help(handler: &str) -> String {
    let (states, args, read) = match handler {
        "TestConsole" => ("out = State([]), err = State([])", "out:, err:", "out"),
        "TestClock" => (
            "now = State(Instant.from_unix_milliseconds(0))",
            "now:",
            "now",
        ),
        "TestStdin" => ("lines = State([])", "lines:", "lines"),
        "TestStdout" => ("out = State(\"\")", "out:", "out"),
        "TestStderr" => ("err = State(\"\")", "err:", "err"),
        "TestFileSystem" => (
            "files = State(TestFiles(files: [], directories: []))",
            "files:",
            "files",
        ),
        "TestHttp" => (
            "server = State(TestServer(respond:, sent: []))",
            "server:",
            "server",
        ),
        _ => (
            "script = State(CommandScript(respond:, received: []))",
            "script:",
            "script",
        ),
    };
    format!(
        "from the next minor version, write `with {states} {{ with {handler}({args}) {{ ... }} }}`, and read the state with `{read}.get()`"
    )
}

/// The kind of the X of an item `X by S`, as messages call it (`[effect.label]`).
fn label_or_effect(is_label: bool) -> &'static str {
    if is_label { "label" } else { "effect" }
}

impl Diagnostic {
    /// E4405: a capability leaves what made it (`[effect.escape]`, `[diag.list]`).
    pub fn from_capability_leak(
        diagnostic: &emela_types::Diagnostic,
        files: &ArenaMap<ModuleId, FileId>,
    ) -> Self {
        let TypeDiagnosticKind::CapabilityLeak { cap, from, made_at } = &diagnostic.kind else {
            unreachable!("only for CapabilityLeak");
        };
        let span_of =
            |s: emela_resolve::hir::Span| files.get(s.module).map(|&file| Span::new(file, s.range));
        let (message, made) = match from {
            emela_types::LeakFrom::With => (
                format!("capability `{cap}` leaves the `with` that made it"),
                "made here; it ends with this `with`".to_owned(),
            ),
            emela_types::LeakFrom::AliasedCall => (
                format!("capability `{cap}` leaves the call that it was passed to"),
                "passed here; it ends with this call".to_owned(),
            ),
            emela_types::LeakFrom::Call(callee) => (
                if callee == "the function" {
                    format!("capability `{cap}` leaves the function that received it")
                } else {
                    format!("capability `{cap}` leaves the `{callee}` that made it")
                },
                if callee == "the function" {
                    "received by this function".to_owned()
                } else {
                    format!("made for this function by `{callee}`")
                },
            ),
            emela_types::LeakFrom::Handler(handler) => (
                format!("capability `{cap}` leaves the handler `{handler}`"),
                String::new(),
            ),
            emela_types::LeakFrom::Quantified => (
                format!(
                    "capability `{cap}` leaves the function that received it: a function of a quantified type cannot return what it receives"
                ),
                String::new(),
            ),
            emela_types::LeakFrom::QuantifiedKept => (
                format!("capability `{cap}` leaves the function that received it"),
                String::new(),
            ),
            emela_types::LeakFrom::QuantifiedReuse => (
                format!(
                    "this function receives a capability of `{cap}` here, and is used elsewhere too: a function bound inside a function is for one capability only"
                ),
                String::new(),
            ),
        };
        let mut out = Diagnostic::error(message).with_code(code::CAPABILITY_LEAK);
        if let Some(span) = diagnostic.span.and_then(span_of) {
            out = out.with_span(span);
        }
        if let Some(at) = made_at.and_then(span_of)
            && !made.is_empty()
        {
            out = out.with_label(at, made);
        }
        match from {
            emela_types::LeakFrom::QuantifiedReuse => {
                out = out.with_help(
                    "bind it as an anonymous function with its type written (`f: fn(...) -> ... = |x| ...`), or make it a top-level fn",
                );
            }
            emela_types::LeakFrom::QuantifiedKept => {
                out = out.with_help(
                    "if the function only uses the capability, bind it as an anonymous function with its type written (`f: fn(...) -> ... = |x| ...`), or make it a top-level fn",
                );
            }
            emela_types::LeakFrom::AliasedCall => {
                out = out.with_note(
                    "an effect alias passed as an argument is a capability for that call only",
                );
            }
            _ => {}
        }
        out
    }

    /// `TypeError` has no location, so the caller passes `span`.
    pub fn from_type_error(error: &TypeError, cons: &TyCons, span: Span) -> Self {
        Diagnostic::type_error(error, cons).with_span(span)
    }

    /// A type mismatch diagnostic without a location.
    fn type_error(error: &TypeError, cons: &TyCons) -> Self {
        let show = |ty: &Ty| format!("`{}`", ty.display(cons));
        let diagnostic = match &*error.kind {
            TypeErrorKind::Mismatch { expected, actual } => {
                let diagnostic = Diagnostic::error(format!(
                    "type mismatch: expected {}, found {}",
                    show(&error.expected),
                    show(&error.actual)
                ));
                if *expected == error.expected && *actual == error.actual {
                    diagnostic
                } else {
                    diagnostic.with_note(format!(
                        "the mismatch is between {} and {}",
                        show(expected),
                        show(actual)
                    ))
                }
            }
            TypeErrorKind::InfiniteType { var, ty } => Diagnostic::error(format!(
                "infinite type: {} occurs in {}",
                show(&Ty::Var(*var)),
                show(ty)
            ))
            .with_note(format!(
                "expected {}, found {}",
                show(&error.expected),
                show(&error.actual)
            )),
        };
        let code = match &*error.kind {
            TypeErrorKind::Mismatch { .. } => code::TYPE_MISMATCH,
            TypeErrorKind::InfiniteType { .. } => code::INFINITE_TYPE,
        };
        diagnostic.with_code(code)
    }
}

impl Diagnostic {
    /// Places that type-checked but cannot be lowered to Core IR yet. The message matches the
    /// type checker's `Unsupported`, and the location is found as in [`Diagnostic::from_type`].
    pub fn from_lower(error: &emela_core::LowerError, files: &ArenaMap<ModuleId, FileId>) -> Self {
        let (diagnostic, span) = match error {
            emela_core::LowerError::Unsupported { what, span } => (
                Diagnostic::error(format!("not supported yet: {what}")),
                span,
            ),
            emela_core::LowerError::MissingExternal {
                name,
                language,
                span,
            } => {
                let target = Target::of_language(language)
                    .map_or_else(|| language.clone(), |t| t.name().to_owned());
                (
                    Diagnostic::error(format!(
                        "external function `{name}` has no `@external({language}, ...)` for target `{target}`"
                    ))
                    .with_code(code::MISSING_EXTERNAL_TARGET)
                    .with_help(format!(
                        "add `@external({language}, ...)`, or avoid calling it from the entry"
                    )),
                    span,
                )
            }
            emela_core::LowerError::SuspendingExport { name, span } => (
                Diagnostic::error(format!(
                    "exported function `{name}` may suspend, which target `native` does not support"
                ))
                .with_code(code::SUSPENDING_EXPORT),
                span,
            ),
            emela_core::LowerError::WasmExport { name, span } => (
                Diagnostic::error(format!(
                    "exported function `{name}` has a `wasm` export, which the WASI 0.3 component target does not support yet"
                )),
                span,
            ),
            emela_core::LowerError::HttpServiceOnC { span } => (
                Diagnostic::error("HTTP services are not supported on target `native` yet")
                    .with_code(code::HTTP_SERVICE_ON_C),
                span,
            ),
            emela_core::LowerError::MissingCoreFile { path, span } => (
                Diagnostic::error(format!(
                    "internal error: the bundled core has no file `{path}`"
                )),
                span,
            ),
        };
        match span.and_then(|s| files.get(s.module).map(|&file| Span::new(file, s.range))) {
            Some(span) => diagnostic.with_span(span),
            None => diagnostic,
        }
    }

    /// The location is a HIR position (module and range), whose file is looked up in `files`.
    /// Positions without source (Prelude declarations) get no location.
    pub fn from_type(
        diagnostic: &emela_types::Diagnostic,
        cons: &TyCons,
        files: &ArenaMap<ModuleId, FileId>,
    ) -> Self {
        let span = diagnostic
            .span
            .and_then(|s| files.get(s.module).map(|&file| Span::new(file, s.range)));
        let show = |ty: &Ty| format!("`{}`", ty.display(cons));
        let mut help = None;
        let mut note = None;
        let mut label: Option<(Span, String)> = None;
        let (severity, code, message) = match &diagnostic.kind {
            TypeDiagnosticKind::CapabilityLeak { .. } => {
                return Diagnostic::from_capability_leak(diagnostic, files);
            }
            TypeDiagnosticKind::Mismatch(error) => {
                let out = Diagnostic::type_error(error, cons);
                return match span {
                    Some(span) => out.with_span(span),
                    None => out,
                };
            }
            // The note and help quote the source, so the frontend adds them.
            TypeDiagnosticKind::MatchOnLogical(m) => {
                let out = Diagnostic::type_error(&m.error, cons);
                return match span {
                    Some(span) => out.with_span(span),
                    None => out,
                };
            }
            TypeDiagnosticKind::WrongTypeArgCount {
                name,
                expected,
                found,
            } => (
                Severity::Error,
                Some(code::WRONG_COUNT),
                format!("wrong number of type arguments: `{name}` takes {expected}, found {found}"),
            ),
            TypeDiagnosticKind::Unsupported { what } => {
                (Severity::Error, None, format!("not supported yet: {what}"))
            }
            TypeDiagnosticKind::WrongArgCount {
                callee,
                expected,
                found,
            } => (
                Severity::Error,
                Some(code::WRONG_COUNT),
                match callee {
                    Some(callee) => format!(
                        "wrong number of arguments: `{callee}` takes {expected}, found {found}"
                    ),
                    None => format!(
                        "wrong number of arguments: this function takes {expected}, found {found}"
                    ),
                },
            ),
            TypeDiagnosticKind::ArgCountOutOfRange {
                callee,
                min,
                max,
                found,
            } => {
                note = Some(DEFAULT_ARGUMENTS_NOTE.to_owned());
                (
                    Severity::Error,
                    Some(code::WRONG_COUNT),
                    format!(
                        "wrong number of arguments: `{callee}` takes {min} to {max}, found {found}"
                    ),
                )
            }
            TypeDiagnosticKind::DefaultsNotEnabled {
                callee,
                expected,
                found,
            } => (
                Severity::Error,
                Some(code::WRONG_COUNT),
                format!("wrong number of arguments: `{callee}` takes {expected}, found {found}"),
            ),
            TypeDiagnosticKind::MissingArgs { callee, params } => {
                note = Some(DEFAULT_ARGUMENTS_NOTE.to_owned());
                let names: Vec<String> = params.iter().map(|p| format!("`{p}`")).collect();
                let plural = if names.len() == 1 { "" } else { "s" };
                (
                    Severity::Error,
                    Some(code::WRONG_COUNT),
                    format!(
                        "missing argument{plural} {} in call of `{callee}`",
                        names.join(", ")
                    ),
                )
            }
            TypeDiagnosticKind::UnknownLabel { callee, label } => (
                Severity::Error,
                Some(code::UNKNOWN_LABEL),
                format!("no parameter named `{label}` in `{callee}`"),
            ),
            TypeDiagnosticKind::LabelOnUnnamedCallee { label } => (
                Severity::Error,
                Some(code::UNKNOWN_LABEL),
                format!("no parameter named `{label}`: a function value has no parameter names"),
            ),
            TypeDiagnosticKind::DuplicateArg { label } => (
                Severity::Error,
                Some(code::DUPLICATE_ARG),
                format!("argument `{label}` given more than once"),
            ),
            TypeDiagnosticKind::MissingPatternFields { ctor, fields } => {
                help = Some("add `..` to ignore the remaining fields".to_owned());
                (
                    Severity::Error,
                    Some(code::MISSING_PATTERN_FIELDS),
                    format!(
                        "pattern `{ctor}` does not mention {}",
                        quoted_list("field", "fields", fields)
                    ),
                )
            }
            TypeDiagnosticKind::PatternFieldCount {
                ctor,
                expected,
                found,
            } => (
                Severity::Error,
                Some(code::WRONG_COUNT),
                format!("pattern `{ctor}` has {expected} fields, found {found}"),
            ),
            TypeDiagnosticKind::NotNumeric { found, integer } => (
                Severity::Error,
                Some(code::NOT_NUMERIC),
                if *integer {
                    format!(
                        "expected an integer (`Int`, `Int64`, `UInt8`, `UInt` or `UInt64`), found {}",
                        show(found)
                    )
                } else {
                    format!(
                        "expected a number (`Int`, `Int64` or `Float`), found {}",
                        show(found)
                    )
                },
            ),
            TypeDiagnosticKind::NegateUnsigned { ty } => (
                Severity::Error,
                Some(code::NOT_NUMERIC),
                format!("unary minus cannot be applied to {}", show(ty)),
            ),
            TypeDiagnosticKind::IntLiteralOutOfRange { literal, ty } => (
                Severity::Error,
                Some(code::INT_LITERAL_OUT_OF_RANGE),
                format!(
                    "integer literal `{literal}` is out of range for {}",
                    show(ty)
                ),
            ),
            TypeDiagnosticKind::NoField { ty, field } => (
                Severity::Error,
                Some(code::NO_FIELD),
                format!("no field `{field}` on type {}", show(ty)),
            ),
            TypeDiagnosticKind::NoFieldOrFunction { ty, name } => (
                Severity::Error,
                Some(code::NO_FIELD),
                format!("no field or function `{name}` for type {}", show(ty)),
            ),
            TypeDiagnosticKind::MethodNotCalled { ty, name, receiver } => {
                let receiver = receiver.as_deref().unwrap_or("x");
                help = Some(format!("call it as `{receiver}.{name}(...)`"));
                (
                    Severity::Error,
                    Some(code::NO_FIELD),
                    format!("no field `{name}` for type {}", show(ty)),
                )
            }
            TypeDiagnosticKind::SelfInDelegation { name, params } => {
                help = Some(format!(
                    "write the parameters: `fn {name}({}) {{ ... }}`",
                    params.join(", ")
                ));
                (
                    Severity::Error,
                    Some(code::SELF_OUTSIDE),
                    "`self` cannot be used on the right of `by` here".to_owned(),
                )
            }
            TypeDiagnosticKind::NoFields { ty, field } => (
                Severity::Error,
                Some(code::NO_FIELDS),
                format!("type {} has no field or function `{field}`", show(ty)),
            ),
            TypeDiagnosticKind::FieldOnUnknownType { field, call } => {
                help = Some("add a type annotation".to_owned());
                let what = if *call {
                    format!("call `{field}`")
                } else {
                    format!("access field `{field}`")
                };
                (
                    Severity::Error,
                    Some(code::FIELD_ON_UNKNOWN_TYPE),
                    format!("the type of this value must be known to {what}"),
                )
            }
            TypeDiagnosticKind::AmbiguousMethod {
                ty,
                name,
                field,
                qualified,
                receiver,
            } => {
                let receiver = receiver.as_deref().unwrap_or("x");
                let mut candidates: Vec<String> = Vec::new();
                if *field {
                    candidates.push(format!("the field `{name}`"));
                }
                candidates.extend(qualified.iter().map(|q| format!("`{q}`")));
                let calls: Vec<String> = qualified
                    .iter()
                    .map(|q| format!("`{q}({receiver})`"))
                    .collect();
                let mut text = format!("write {}", or_list(&calls));
                if *field {
                    text.push_str(&format!(
                        ", or take the field out first (`f = {receiver}.{name}`)"
                    ));
                }
                help = Some(text);
                (
                    Severity::Error,
                    Some(code::AMBIGUOUS_METHOD),
                    format!(
                        "ambiguous method `{name}` for {}: {}",
                        show(ty),
                        and_list(&candidates)
                    ),
                )
            }
            TypeDiagnosticKind::OpaqueField { ty, field } => (
                Severity::Error,
                Some(code::OPAQUE_OUTSIDE_MODULE),
                format!(
                    "cannot access field `{field}` of opaque type {} outside its module",
                    show(ty)
                ),
            ),
            TypeDiagnosticKind::MissingParamType { param } => (
                Severity::Error,
                Some(code::MISSING_PARAM_TYPE),
                format!("parameter `{param}` of a top-level function needs a type"),
            ),
            TypeDiagnosticKind::MissingLocalFnParamType { param } => (
                Severity::Error,
                Some(code::MISSING_PARAM_TYPE),
                format!("parameter `{param}` of a local function needs a type"),
            ),
            TypeDiagnosticKind::MissingInitParamType { handler, param } => (
                Severity::Error,
                Some(code::MISSING_PARAM_TYPE),
                format!("parameter `{param}` of the `init` of `{handler}` needs a type"),
            ),
            TypeDiagnosticKind::MissingLayerParamType { layer, param } => (
                Severity::Error,
                Some(code::MISSING_PARAM_TYPE),
                format!("parameter `{param}` of layer `{layer}` needs a type"),
            ),
            TypeDiagnosticKind::NonExhaustiveMatch { missing, .. } => (
                Severity::Error,
                Some(code::NON_EXHAUSTIVE_MATCH),
                format!(
                    "non-exhaustive match: {} not covered",
                    quoted_list("pattern", "patterns", missing)
                ),
            ),
            TypeDiagnosticKind::RefutableBinding { missing, ensure } => {
                let write = if *ensure {
                    "`match` or `ensure ... instead`"
                } else {
                    "`match`"
                };
                help = Some(format!("use {write} to handle the other cases"));
                (
                    Severity::Error,
                    Some(code::REFUTABLE_BINDING),
                    format!(
                        "refutable pattern in binding: {} not covered",
                        quoted_list("pattern", "patterns", missing)
                    ),
                )
            }
            TypeDiagnosticKind::ConstInBinding { name } => {
                help = Some("use `match` to compare a value with a const".to_owned());
                (
                    Severity::Error,
                    Some(code::REFUTABLE_BINDING),
                    format!("cannot write const `{name}` in the pattern of a binding"),
                )
            }
            TypeDiagnosticKind::UnusedDerive { trait_name, ty } => {
                // dbg and a failed assert show a value by its Show if it has one (spec 10.6,
                // 13.2), and do not count as uses.
                help = Some(if trait_name == "Show" {
                    format!(
                        "remove it from `derive`; `dbg` then shows `{ty}` as constructed, and a failed `assert` no longer shows its values"
                    )
                } else {
                    "remove it from `derive`".to_owned()
                });
                (
                    Severity::Warning,
                    Some(code::UNUSED_DERIVE),
                    format!("derived `{trait_name}` for `{ty}` is never used"),
                )
            }
            TypeDiagnosticKind::MainValueDiscarded { ty } => {
                help =
                    Some("return `()`, or return an `ExitCode` to choose the exit code".to_owned());
                (
                    Severity::Warning,
                    Some(code::MAIN_VALUE_DISCARDED),
                    format!("the value of type `{ty}` returned by `main` is discarded"),
                )
            }
            TypeDiagnosticKind::UnusedTypeParam { param, function } => {
                help = Some(format!(
                    "a call cannot determine `{param}`; remove it, or use it in a parameter, the return type, `fails` or `uses`"
                ));
                (
                    Severity::Warning,
                    Some(code::UNUSED_TYPE_PARAM),
                    format!(
                        "type parameter `{param}` of `{function}` does not appear in its signature"
                    ),
                )
            }
            TypeDiagnosticKind::UnreachableArm => (
                Severity::Warning,
                Some(code::UNREACHABLE_MATCH_ARM),
                "unreachable match arm".to_owned(),
            ),
            TypeDiagnosticKind::UnreachableInstead => {
                note = Some(ENSURE_NOTE.to_owned());
                help = Some("the pattern always matches; write it as a binding".to_owned());
                (
                    Severity::Warning,
                    Some(code::UNREACHABLE_MATCH_ARM),
                    "unreachable `instead` block".to_owned(),
                )
            }
            TypeDiagnosticKind::UnhandledErrors {
                errors,
                declared,
                layer_arg,
                default_value,
            } => {
                let list = quoted_list("error", "errors", errors);
                if let Some(arg) = layer_arg {
                    help = Some(layer_arg_help(arg));
                    (
                        Severity::Error,
                        Some(code::UNDECLARED_ERRORS),
                        format!("unhandled {list}"),
                    )
                } else if *declared {
                    help = Some("add it to `fails` or handle it with `escape`".to_owned());
                    let verb = if errors.len() == 1 { "is" } else { "are" };
                    (
                        Severity::Error,
                        Some(code::UNDECLARED_ERRORS),
                        format!("{list} {verb} not declared in `fails`"),
                    )
                } else {
                    // The `fails` of the fn is not that of a default value (`[fn.args]`).
                    help = Some(if *default_value {
                        note = Some(DEFAULT_ARGUMENTS_NOTE.to_owned());
                        "handle it with `escape`".to_owned()
                    } else {
                        "handle it with `escape`, or declare it with `fails`".to_owned()
                    });
                    (
                        Severity::Error,
                        Some(code::UNDECLARED_ERRORS),
                        format!("unhandled {list}"),
                    )
                }
            }
            TypeDiagnosticKind::NotAnError { found } => (
                Severity::Error,
                Some(code::NOT_AN_ERROR),
                format!("expected an error value, found {}", show(found)),
            ),
            TypeDiagnosticKind::EscapeArmNotError => (
                Severity::Error,
                Some(code::INVALID_ESCAPE_ARM),
                "escape arms must match an error constructor or `_`".to_owned(),
            ),
            TypeDiagnosticKind::EscapeWildcardGuard => (
                Severity::Error,
                Some(code::INVALID_ESCAPE_ARM),
                "a `_` escape arm cannot have a guard".to_owned(),
            ),
            TypeDiagnosticKind::ErrorSetMismatch { expected, found } => (
                Severity::Error,
                Some(code::UNDECLARED_ERRORS),
                format!("error set mismatch: expected `fails {expected}`, found `fails {found}`"),
            ),
            TypeDiagnosticKind::UnraisedError { error } => (
                Severity::Warning,
                Some(code::UNRAISED_ERROR),
                format!("error `{error}` is never raised here"),
            ),
            TypeDiagnosticKind::NoErrorRaised => (
                Severity::Warning,
                Some(code::UNRAISED_ERROR),
                "no error is raised here".to_owned(),
            ),
            TypeDiagnosticKind::UnusedProvider { effect, is_label } => (
                Severity::Warning,
                Some(code::UNUSED_PROVIDER),
                format!(
                    "{} `{effect}` is listed here but never used",
                    label_or_effect(*is_label)
                ),
            ),
            TypeDiagnosticKind::ExportOutsideEntry { attr } => (
                Severity::Error,
                Some(code::EXPORT_OUTSIDE_ENTRY),
                format!("`@{attr}` is only allowed in the entry module"),
            ),
            TypeDiagnosticKind::NotEntryAdapter { name } => (
                Severity::Error,
                Some(code::NOT_ENTRY_ADAPTER),
                match name {
                    Some(name) => format!("`{name}` is not an entry adapter"),
                    None => "the argument of `@entry` must name an entry adapter".to_owned(),
                },
            ),
            TypeDiagnosticKind::DuplicateExport { name, target } => (
                Severity::Error,
                Some(code::DUPLICATE_EXPORT),
                format!("`{name}` is exported twice for target `{target}`"),
            ),
            TypeDiagnosticKind::NotBoundary { function, ty, ret } => (
                Severity::Error,
                Some(code::NOT_BOUNDARY_EXPORT),
                if *ret {
                    format!("exported function `{function}` cannot return `{ty}`")
                } else {
                    format!("exported function `{function}` cannot take `{ty}`")
                },
            ),
            TypeDiagnosticKind::NotBoundaryExternal {
                function,
                ty,
                place,
                what,
            } => {
                help = Some(match what {
                    NonBoundary::Function => {
                        "wait for the host with an `@external suspend fn`, or hold a function of the host as a value of an `@external type`"
                            .to_owned()
                    }
                    NonBoundary::TypeParam => format!("write a boundary type in place of `{ty}`"),
                    NonBoundary::GeneralizedParam => {
                        "add a type annotation with a boundary type".to_owned()
                    }
                    NonBoundary::SelfParam => {
                        "convert the value to a boundary type, and pass that".to_owned()
                    }
                    NonBoundary::Undetermined => "add a type annotation".to_owned(),
                    NonBoundary::Other => "convert it to boundary types inside a handler".to_owned(),
                });
                let cannot = match place {
                    BoundaryPlace::Param => "cannot take",
                    BoundaryPlace::Return => "cannot return",
                    BoundaryPlace::TypeParam(_) => "cannot be",
                };
                let message = match (place, what) {
                    (
                        BoundaryPlace::TypeParam(param),
                        NonBoundary::TypeParam
                        | NonBoundary::GeneralizedParam
                        | NonBoundary::SelfParam,
                    ) => format!(
                        "type parameter `{param}` of external function `{function}` {cannot} `{ty}`: a type parameter can stand for a type that is not a boundary type"
                    ),
                    (BoundaryPlace::TypeParam(param), NonBoundary::Undetermined) => format!(
                        "cannot infer the type given to type parameter `{param}` of external function `{function}`"
                    ),
                    (BoundaryPlace::TypeParam(param), _) => format!(
                        "type parameter `{param}` of external function `{function}` {cannot} `{ty}`: it is not a boundary type"
                    ),
                    (_, NonBoundary::Function) => format!(
                        "external function `{function}` {cannot} a function: a function type is not a boundary type"
                    ),
                    _ => format!(
                        "external function `{function}` {cannot} `{ty}`: it is not a boundary type"
                    ),
                };
                (Severity::Error, Some(code::NOT_BOUNDARY_EXTERNAL), message)
            }
            TypeDiagnosticKind::ExportFails { function, errors } => (
                Severity::Error,
                Some(code::UNDECLARED_EFFECTS),
                format!("exported function `{function}` cannot fail with `{errors}`"),
            ),
            TypeDiagnosticKind::EntryMismatch { entry, adapter } => (
                Severity::Error,
                Some(code::ENTRY_MISMATCH),
                format!("`{entry}` does not fit `{adapter}`"),
            ),
            TypeDiagnosticKind::UnknownOperation { effect, op } => (
                Severity::Error,
                Some(code::UNKNOWN_OPERATION),
                format!("effect `{effect}` has no operation `{op}`"),
            ),
            TypeDiagnosticKind::BoundOpThroughCapability { op, ty } => {
                help = Some(format!("call it as `{}.{op}()`", ty.to_lowercase()));
                (
                    Severity::Error,
                    Some(code::JOIN_THROUGH_CAPABILITY),
                    format!("`{op}` is called on a `{ty}`, not through a capability"),
                )
            }
            TypeDiagnosticKind::RenamedOperation { old, new } => {
                help = Some(format!("write `{new}`"));
                (
                    Severity::Error,
                    Some(code::RENAMED_IN_STD),
                    format!("`{old}` was renamed `{new}`"),
                )
            }
            TypeDiagnosticKind::UnhandledEffects {
                effects,
                context,
                in_task,
                hosts,
                process,
                bound,
                external,
                io,
            } => {
                if *in_task {
                    note = Some(
                        "tasks get their handlers from outside the `with` of their group, so `with` inside it does not reach them"
                            .to_owned(),
                    );
                }
                // A with outside the group does not provide a host effect either, so what matters is
                // where Io comes from (`[effect.host-access]`).
                if let Some(io) = io
                    && (!*in_task || hosts.len() == effects.len())
                {
                    let from = match &**io {
                        IoSource::Named(name) => format!("`{name}`"),
                        IoSource::Call => "this call".to_owned(),
                    };
                    note = Some(format!(
                        "`Io` comes from {from}, and a `with` does not remove it"
                    ));
                }
                // Only the entry provides a host effect (`[effect.host]`): name it and what it
                // provides.
                if !hosts.is_empty()
                    && let Some(entry) = host_entry(context)
                {
                    let provided = context.provided_hosts();
                    // The host effects Async and Io, then the host kinds.
                    let quoted: Vec<String> = provided.iter().map(|e| format!("`{e}`")).collect();
                    let (effects, kinds) = quoted.split_at(quoted.len().min(2));
                    let provided = match kinds {
                        [] => format!("only {}", and_list(effects)),
                        [kind] => format!("{}, and the host kind {kind}", and_list(effects)),
                        kinds => {
                            format!(
                                "{}, and the host kinds {}",
                                and_list(effects),
                                and_list(kinds)
                            )
                        }
                    };
                    let missing: Vec<String> = hosts.iter().map(|e| format!("`{e}`")).collect();
                    note = Some(format!(
                        "{entry} provides {provided}, not {}",
                        or_list(&missing)
                    ));
                }
                let list = quoted_list("effect", "effects", effects);
                let verb = if effects.len() == 1 { "is" } else { "are" };
                let message = match context {
                    EffectContext::Declared => {
                        help = Some(if *in_task {
                            "add it to `uses` or provide it with `with` outside the group"
                                .to_owned()
                        } else {
                            "add it to `uses` or provide it with `with`".to_owned()
                        });
                        format!("{list} {verb} not declared in `uses`")
                    }
                    EffectContext::Const => format!("constant values cannot use {list}"),
                    // The `uses` of the fn is not that of a default value (`[fn.args]`).
                    EffectContext::DefaultValue => {
                        help = Some(if *in_task {
                            "provide it with `with` outside the group".to_owned()
                        } else {
                            "provide it with `with`".to_owned()
                        });
                        format!("default values cannot use {list}")
                    }
                    EffectContext::LayerArg(arg) => {
                        help = Some(layer_arg_help(arg));
                        format!("arguments in layer `{}` cannot use {list}", arg.layer)
                    }
                    EffectContext::Main => {
                        help = Some(if *in_task {
                            "provide it with `with` outside the group".to_owned()
                        } else {
                            "provide it with `with`".to_owned()
                        });
                        format!("{list} {verb} not provided in `main`")
                    }
                    EffectContext::Export { name, .. } => {
                        help = Some(if *in_task {
                            "provide it with `with` outside the group".to_owned()
                        } else {
                            "provide it with `with`".to_owned()
                        });
                        format!("{list} {verb} not provided in exported function `{name}`")
                    }
                    EffectContext::Test { name } => {
                        help = Some(if *in_task {
                            "provide it with `with` outside the group".to_owned()
                        } else {
                            "provide it with `with`".to_owned()
                        });
                        format!("{list} {verb} not provided in test function `{name}`")
                    }
                };
                // A bound item provides nothing by name (`[effect.with]`).
                if let Some(bound) = bound {
                    let emela_types::BoundItem {
                        span,
                        name,
                        effect,
                        keep_name,
                    } = bound.as_ref();
                    note = Some(format!(
                        "`{name}` is a bound item, so it does not provide `{effect}` by name"
                    ));
                    help = Some(if *keep_name {
                        format!("call through `{name}`")
                    } else {
                        format!("remove `{name} =` to provide it by name, or call through `{name}`")
                    });
                    if let Some(&file) = files.get(span.module) {
                        label = Some((
                            Span::new(file, span.range),
                            format!("`{name}` is bound here"),
                        ));
                    }
                }
                // A with cannot provide a host effect (`[effect.host]`).
                if hosts.len() == effects.len() {
                    help = None;
                }
                if *process {
                    help = Some(
                        "`Platform` has only the handlers every host has; use `Process` for the ones that need a process"
                            .to_owned(),
                    );
                }
                // Only the handlers of M remove the External of M (`[effect.external]`): neither
                // `uses` nor `with` helps.
                if let Some(module) = external {
                    help = Some(format!(
                        "`External` of `{module}` is removed only in the handlers of `{module}`; call it in a handler of `{module}`, or declare in `{module}` an effect and a handler that call it"
                    ));
                }
                (Severity::Error, Some(code::UNDECLARED_EFFECTS), message)
            }
            TypeDiagnosticKind::EffectSetMismatch {
                expected,
                found,
                widened,
                external,
            } => {
                if *widened {
                    help = Some(
                        "take the capability as a parameter `use E`, or capture it in a closure"
                            .to_owned(),
                    );
                }
                if let Some(module) = external {
                    help = Some(format!(
                        "`External` of `{module}` is removed only in the handlers of `{module}`"
                    ));
                }
                (
                    Severity::Error,
                    Some(code::UNDECLARED_EFFECTS),
                    format!(
                        "effect set mismatch: expected `uses {expected}`, found `uses {found}`"
                    ),
                )
            }
            TypeDiagnosticKind::CapabilityInOpResult { op, ty } => {
                help = Some(
                    "hand out a capability with a handler member (`with c = Pool.Conn()`)"
                        .to_owned(),
                );
                (
                    Severity::Error,
                    Some(code::CAPABILITY_IN_OP_RESULT),
                    format!(
                        "the result of operation `{op}` cannot contain a capability type: `{ty}`"
                    ),
                )
            }
            TypeDiagnosticKind::CapabilityInError { ty, through } => {
                note = through
                    .as_ref()
                    .map(|through| format!("`{through}` holds `{ty}`"));
                help = Some("return the capability as a value, for example in an enum".to_owned());
                (
                    Severity::Error,
                    Some(code::CAPABILITY_IN_ERROR),
                    format!("an error cannot hold a capability: `{ty}`"),
                )
            }
            TypeDiagnosticKind::BoundTypeOutsideHandler { ty, effect } => {
                note = Some(format!(
                    "a value of `{ty}` lives only while a capability of `{effect}` does, so only a handler of `{effect}` can make one"
                ));
                (
                    Severity::Error,
                    Some(code::BOUND_TYPE_OUTSIDE_HANDLER),
                    format!("a value of `{ty}` can only be made inside a handler of `{effect}`"),
                )
            }
            TypeDiagnosticKind::CapabilitySetMismatch { expected, found } => (
                Severity::Error,
                Some(code::TYPE_MISMATCH),
                format!("capability set mismatch: expected `{expected}`, found `{found}`"),
            ),
            TypeDiagnosticKind::MissingHandlerOps {
                handler,
                ops,
                members,
            } => {
                let mut missing = Vec::new();
                if !ops.is_empty() {
                    missing.push(quoted_list("operation", "operations", ops));
                }
                if !members.is_empty() {
                    missing.push(quoted_list("handler member", "handler members", members));
                }
                (
                    Severity::Error,
                    Some(code::MISSING_HANDLER_OPS),
                    format!(
                        "handler `{handler}` does not implement {}",
                        missing.join(" or ")
                    ),
                )
            }
            TypeDiagnosticKind::MissingMemberArgs {
                member,
                effect,
                params,
            } => {
                let args: Vec<String> = params.iter().map(|p| format!("{p}: ...")).collect();
                help = Some(format!("write `{effect}.{member}({})`", args.join(", ")));
                (
                    Severity::Error,
                    Some(code::INIT_ARGS_MISMATCH),
                    format!("handler member `{member}` needs arguments"),
                )
            }
            TypeDiagnosticKind::BoundLayer { layer } => (
                Severity::Error,
                Some(code::MEMBER_ITEM_FORM),
                format!(
                    "layer `{layer}` cannot be bound to a name: it provides more than one effect"
                ),
            ),
            TypeDiagnosticKind::MemberOutsideInit {
                member,
                effect,
                kind,
                through,
            } => {
                let args = if *kind == MemberKind::Static {
                    ""
                } else {
                    "(...)"
                };
                help = Some(open_as_item(effect, through, |through| {
                    format!(
                        "open it as an item of `with`: `with x = {through}.{member}{args} {{ ... }}`"
                    )
                }));
                // A form that is deprecated is not told for the others.
                let in_init = if *kind == MemberKind::Init {
                    " or called in an `init`"
                } else {
                    ""
                };
                (
                    Severity::Error,
                    Some(code::MEMBER_OUTSIDE_INIT),
                    format!("handler member `{member}` can only be opened in `with`{in_init}"),
                )
            }
            TypeDiagnosticKind::MemberInInit {
                member,
                effect,
                through,
            } => {
                help = Some(open_as_item(effect, through, |through| {
                    format!(
                        "open it in a `dyn handler`, around its `provide`: `with x = {through}.{member}(...) {{ provide {{ ... }} }}`"
                    )
                }));
                (
                    Severity::Warning,
                    Some(code::MEMBER_IN_INIT),
                    format!("opening handler member `{member}` in an `init` is deprecated"),
                )
            }
            TypeDiagnosticKind::InnerHandlerMismatch {
                handler,
                member,
                effect,
                reason,
            } => {
                let message = match reason.as_ref() {
                    InnerHandlerMismatch::Params { params, found } => {
                        help = Some(format!("write `init{params} {{ ... }}`"));
                        match found {
                            Some(found) => format!(
                                "the init of `{handler}` takes `{found}`, but handler member `{member}` of `{effect}` takes `{params}`"
                            ),
                            None => format!(
                                "`{handler}` has no init, but handler member `{member}` of `{effect}` takes `{params}`"
                            ),
                        }
                    }
                    InnerHandlerMismatch::Effect { expected, found } => format!(
                        "`{handler}` implements `{found}`, but handler member `{member}` of `{effect}` is `{expected}`"
                    ),
                    InnerHandlerMismatch::Form { member: kind } => {
                        let (what, fix) = match kind {
                            MemberKind::Init => (
                                "declared with `handler` and parameters",
                                format!("write `handler {member}: ...` with an `init`"),
                            ),
                            MemberKind::Static => (
                                "a static `handler`",
                                format!("write `handler {member} {{ ... }}`"),
                            ),
                            MemberKind::Dyn => (
                                "a `dyn handler`",
                                format!("write `dyn handler {member}(...) {{ ... }}`"),
                            ),
                        };
                        help = Some(fix);
                        format!("handler member `{member}` of `{effect}` is {what}")
                    }
                };
                (Severity::Error, Some(code::INNER_HANDLER_MISMATCH), message)
            }
            TypeDiagnosticKind::SuspendingMemberPart {
                is_dyn,
                member,
                effect,
                call,
            } => {
                let form = if *is_dyn {
                    "suspend dyn handler"
                } else {
                    "suspend handler"
                };
                help = Some(format!("declare `{member}` as a `{form}` in the effect"));
                (
                    Severity::Error,
                    Some(code::SUSPENDING_FN_OP),
                    format!(
                        "{}, but handler member `{member}` of `{effect}` is not a `{form}`",
                        suspending_cause(call)
                    ),
                )
            }
            TypeDiagnosticKind::SharedOperationName {
                handler,
                op,
                first,
                second,
                is_member,
            } => {
                help = Some(if *is_member {
                    format!("declare `{first}` and `{second}` in separate handler members")
                } else {
                    format!("implement `{first}` and `{second}` in separate handlers")
                });
                let subject = if *is_member {
                    "handler member"
                } else {
                    "handler"
                };
                (
                    Severity::Error,
                    Some(code::REPEATED_IN_HANDLER_HEAD),
                    format!(
                        "effects `{first}` and `{second}` of {subject} `{handler}` both have `{op}`"
                    ),
                )
            }
            TypeDiagnosticKind::RepeatedHandlerEffect {
                handler,
                effect,
                is_member,
            } => {
                let subject = if *is_member {
                    "handler member"
                } else {
                    "handler"
                };
                (
                    Severity::Error,
                    Some(code::REPEATED_IN_HANDLER_HEAD),
                    format!("effect `{effect}` is listed more than once in {subject} `{handler}`"),
                )
            }
            TypeDiagnosticKind::MissingCapabilityEffects {
                expected,
                found,
                missing,
            } => {
                note = Some(
                    "a capability can be passed as fewer of its effects, but not as more".into(),
                );
                let missing: Vec<String> = missing.iter().map(|m| format!("`{m}`")).collect();
                (
                    Severity::Error,
                    Some(code::MISSING_CAPABILITY_EFFECTS),
                    format!(
                        "expected `{expected}`, found `{found}`, which does not have {}",
                        missing.join(", ")
                    ),
                )
            }
            TypeDiagnosticKind::DuplicateHandlerOp { op } => (
                Severity::Error,
                Some(code::DUPLICATE_HANDLER_OP),
                format!("operation `{op}` is implemented more than once"),
            ),
            TypeDiagnosticKind::HandlerOpArgCount {
                op,
                member,
                expected,
                found,
            } => (
                Severity::Error,
                Some(code::WRONG_COUNT),
                format!(
                    "wrong number of parameters: {} `{op}` takes {expected}, found {found}",
                    if *member {
                        "handler member"
                    } else {
                        "operation"
                    }
                ),
            ),
            TypeDiagnosticKind::HandlerCycle { cycle } => {
                let path: Vec<String> = cycle.iter().map(|h| format!("`{h}`")).collect();
                (
                    Severity::Error,
                    Some(code::HANDLER_CYCLE),
                    format!("handlers depend on each other: {}", path.join(" -> ")),
                )
            }
            TypeDiagnosticKind::ConstCycle { cycle } => {
                let path: Vec<String> = cycle.iter().map(|c| format!("`{c}`")).collect();
                (
                    Severity::Error,
                    Some(code::CONST_CYCLE),
                    format!("constants refer to each other: {}", path.join(" -> ")),
                )
            }
            TypeDiagnosticKind::HandlerCtorOutsideInit { handler, item } => {
                help = Some(format!(
                    "use `with {item} {{ ... }}`; `init` and `release` run there"
                ));
                (
                    Severity::Error,
                    Some(code::HANDLER_CTOR_OUTSIDE_INIT),
                    format!("handler `{handler}` can only be constructed in its own `init`"),
                )
            }
            TypeDiagnosticKind::MissingInit { handler } => {
                help = Some("add `init { ... }` that returns `Self(...)`".to_owned());
                (
                    Severity::Error,
                    Some(code::MISSING_INIT),
                    format!("handler `{handler}` has fields but no `init`"),
                )
            }
            TypeDiagnosticKind::MissingInitArgs { handler, params } => {
                let args: Vec<String> = params.iter().map(|p| format!("{p}: ...")).collect();
                help = Some(format!("write `{handler}({})`", args.join(", ")));
                (
                    Severity::Error,
                    Some(code::INIT_ARGS_MISMATCH),
                    format!("handler `{handler}` needs arguments for its `init`"),
                )
            }
            TypeDiagnosticKind::MissingLayerArgs { layer, params } => {
                let args: Vec<String> = params.iter().map(|p| format!("{p}: ...")).collect();
                help = Some(format!("write `{layer}({})`", args.join(", ")));
                (
                    Severity::Error,
                    Some(code::INIT_ARGS_MISMATCH),
                    format!("layer `{layer}` needs arguments"),
                )
            }
            TypeDiagnosticKind::UnexpectedInitArgs { name, kind, parens } => {
                help = Some(if *parens {
                    format!("write `{name}()`")
                } else {
                    format!("write `{name}` without parentheses")
                });
                (
                    Severity::Error,
                    Some(code::INIT_ARGS_MISMATCH),
                    format!("{kind} `{name}` takes no arguments"),
                )
            }
            TypeDiagnosticKind::ItemWithoutParens { name, kind } => {
                help = Some(format!("write `{name}()`"));
                (
                    Severity::Error,
                    Some(code::ITEM_WITHOUT_PARENS),
                    format!("{kind} `{name}` is opened without parentheses"),
                )
            }
            TypeDiagnosticKind::ReleaseFails { handler, errors } => {
                help = Some(
                    "handle it with `escape`, or turn it into a defect with `panic`".to_owned(),
                );
                let list = quoted_list("error", "errors", errors);
                (
                    Severity::Error,
                    Some(code::RELEASE_FAILS),
                    format!(
                        "`release` of handler `{handler}` cannot fail, but this may fail with {list}"
                    ),
                )
            }
            TypeDiagnosticKind::ReleaseYields { handler } => {
                help = Some(
                    "yield the value at the end of the code inside the `with` instead".to_owned(),
                );
                (
                    Severity::Error,
                    Some(code::RELEASE_YIELDS),
                    format!("a release cannot `yield`, but `release` of handler `{handler}` may"),
                )
            }
            TypeDiagnosticKind::DuplicateLayerEffect {
                layer,
                effect,
                first,
                second,
                items,
                is_member,
            } => {
                let message = if first == second {
                    let kind = if *is_member {
                        "handler member"
                    } else {
                        "handler"
                    };
                    format!("{kind} `{first}` appears more than once in layer `{layer}`")
                } else {
                    format!(
                        "effect `{effect}` is provided by both `{first}` and `{second}` in layer `{layer}`"
                    )
                };
                if first != second {
                    let (layer, second) = &**items;
                    help = Some(format!(
                        "keep one of them, or override it with `with {layer}, {second} {{ ... }}`"
                    ));
                }
                (Severity::Error, Some(code::DUPLICATE_LAYER_EFFECT), message)
            }
            TypeDiagnosticKind::LayerCycle { cycle } => {
                let path: Vec<String> = cycle.iter().map(|l| format!("`{l}`")).collect();
                (
                    Severity::Error,
                    Some(code::LAYER_CYCLE),
                    format!("layers include each other: {}", path.join(" -> ")),
                )
            }
            TypeDiagnosticKind::MissingEffectTypeArgs {
                effect,
                params,
                handler,
                open,
            } => {
                let holes = vec!["..."; params.len()].join(", ");
                let message = match handler {
                    Some(handler) => {
                        help = Some(format!(
                            "write the types, like `handler {handler}: {effect}[{holes}]`, or give the handler type parameters, like `handler {handler}[{params}]: {effect}[{params}]`",
                            params = params.join(", ")
                        ));
                        format!(
                            "handler `{handler}` must implement `{effect}[{}]` with concrete types",
                            params.join(", ")
                        )
                    }
                    None => {
                        let types = format!("write the types, like `{effect}[{holes}]`");
                        help = Some(match open {
                            Some(open) => format!("{types}, or open a new one: `{open}`"),
                            None => types,
                        });
                        format!(
                            "missing type arguments for effect `{effect}[{}]`",
                            params.join(", ")
                        )
                    }
                };
                (
                    Severity::Error,
                    Some(code::MISSING_EFFECT_TYPE_ARGS),
                    message,
                )
            }
            TypeDiagnosticKind::HandlerParamNotType { handler, param } => (
                Severity::Error,
                Some(code::EFFECT_PARAM_NOT_TYPE),
                format!(
                    "type parameter `{param}` of handler `{handler}` is used as a set, but handler type parameters must be ordinary types"
                ),
            ),
            TypeDiagnosticKind::UnusedHandlerParam { handler, param } => (
                Severity::Error,
                Some(code::UNUSED_HANDLER_PARAM),
                format!(
                    "type parameter `{param}` of handler `{handler}` does not appear in its effects, fields or init parameters"
                ),
            ),
            TypeDiagnosticKind::InnerHandlerTypeParams { handler } => {
                help = Some(
                    "an inner handler implements a handler member declared by the effect; use the type parameters of the outer handler"
                        .into(),
                );
                (
                    Severity::Error,
                    Some(code::MISPLACED_TYPE_PARAMS),
                    format!("inner handler `{handler}` cannot have type parameters"),
                )
            }
            TypeDiagnosticKind::HandlerArgsUnknown { handler, reason } => {
                let name = handler.split('[').next().unwrap_or(handler);
                help = Some(format!("write them, like `{name}[...]`"));
                let message = match reason {
                    emela_types::HandlerArgsReason::Unknown => {
                        format!("cannot infer the type arguments of handler `{handler}`")
                    }
                    emela_types::HandlerArgsReason::Layer => {
                        note = Some(
                            "a layer infers type arguments only from the arguments of init".into(),
                        );
                        format!("cannot infer the type arguments of handler `{handler}`")
                    }
                    emela_types::HandlerArgsReason::Several { first, second } => format!(
                        "cannot infer the type arguments of handler `{handler}`: both `{first}` and `{second}` fit"
                    ),
                    emela_types::HandlerArgsReason::Overrides { effect, other, at } => {
                        if let Some(&file) = files.get(at.module) {
                            label = Some((
                                Span::new(file, at.range),
                                format!("`{other}` provides `{effect}` here"),
                            ));
                        }
                        format!(
                            "cannot infer the type arguments of handler `{handler}`: it may override `{effect}` of `{other}`"
                        )
                    }
                };
                (Severity::Error, Some(code::HANDLER_ARGS_UNKNOWN), message)
            }
            TypeDiagnosticKind::EffectParamNotType { effect, param } => (
                Severity::Error,
                Some(code::EFFECT_PARAM_NOT_TYPE),
                format!(
                    "type parameter `{param}` of effect `{effect}` is used as a set, but effect type parameters must be ordinary types"
                ),
            ),
            TypeDiagnosticKind::LabelBase {
                label,
                base,
                reason,
            } => {
                let why = match reason {
                    emela_types::LabelBaseReason::Label(inner) => {
                        help = Some(format!(
                            "write `effect {label} of {inner}`; `{base}` can still be plugged into it with `with {label} by {base}`"
                        ));
                        format!("`{base}` is a label")
                    }
                    emela_types::LabelBaseReason::BuiltIn => {
                        format!("`{base}` is a built-in effect")
                    }
                };
                (
                    Severity::Error,
                    Some(code::LABEL_BASE),
                    format!("label `{label}` cannot stand for `{base}`: {why}"),
                )
            }
            TypeDiagnosticKind::SourceMismatch {
                effect,
                label_of,
                source,
                reason,
            } => {
                let x = label_or_effect(label_of.is_some());
                let message = match (reason, label_of) {
                    (SourceMismatchReason::Provides(provided), Some(base)) => format!(
                        "label `{effect}` stands for `{base}`, but `{source}` provides `{provided}`"
                    ),
                    (SourceMismatchReason::Provides(provided), None) => format!(
                        "effect `{effect}` cannot be served by `{source}`: it provides `{provided}`"
                    ),
                    (SourceMismatchReason::Type(ty), _) => format!(
                        "{x} `{effect}` cannot be served by `{source}`: its type is `{}`",
                        ty.display(cons)
                    ),
                    (SourceMismatchReason::Itself, _) => {
                        format!("{x} `{effect}` cannot be served by itself")
                    }
                };
                (Severity::Error, Some(code::SOURCE_MISMATCH), message)
            }
            TypeDiagnosticKind::ProvidedTwice { effect, is_label } => (
                Severity::Error,
                Some(code::PROVIDED_TWICE),
                format!(
                    "{} `{effect}` is given a provider more than once in this `with`",
                    label_or_effect(*is_label)
                ),
            ),
            TypeDiagnosticKind::HandlerOfLabel {
                handler,
                item,
                label,
                base,
                owner,
            } => {
                let verb = if owner.is_some() {
                    "write"
                } else {
                    "implement"
                };
                help = Some(format!(
                    "{verb} `{base}` instead, and plug it in with `with {label} by {item}`"
                ));
                let subject = if owner.is_some() {
                    "handler member"
                } else {
                    "handler"
                };
                (
                    Severity::Error,
                    Some(code::UNIMPLEMENTABLE_BY_HANDLER),
                    format!("{subject} `{handler}` cannot implement label `{label}`"),
                )
            }
            TypeDiagnosticKind::HostEffectHandler {
                handler,
                effect,
                is_member,
            } => {
                let subject = if *is_member {
                    "handler member"
                } else {
                    "handler"
                };
                (
                    Severity::Error,
                    Some(code::UNIMPLEMENTABLE_BY_HANDLER),
                    format!(
                        "{subject} `{handler}` cannot implement `{effect}`: only the host provides it"
                    ),
                )
            }
            TypeDiagnosticKind::IntrinsicHandler {
                handler,
                effect,
                provider,
                is_member,
            } => {
                let subject = if *is_member {
                    "handler member"
                } else {
                    "handler"
                };
                (
                    Severity::Error,
                    Some(code::UNIMPLEMENTABLE_BY_HANDLER),
                    format!(
                        "{subject} `{handler}` cannot implement `{effect}`: only `{provider}` provides it"
                    ),
                )
            }
            TypeDiagnosticKind::OpTypeParams { op } => (
                Severity::Error,
                Some(code::MISPLACED_TYPE_PARAMS),
                format!(
                    "operation `{op}` cannot have type parameters: only built-in effects may declare them"
                ),
            ),
            TypeDiagnosticKind::UseHostEffect {
                effect,
                bound,
                host_kind,
                external,
            } => {
                let verb = if *bound { "bound" } else { "used with `use`" };
                let message = if *external {
                    format!("`{effect}` cannot be {verb}")
                } else if *host_kind {
                    format!("`{effect}` is a host kind and cannot be {verb}")
                } else {
                    format!("`{effect}` is a host effect and cannot be {verb}")
                };
                (Severity::Error, Some(code::USE_HOST_EFFECT), message)
            }
            TypeDiagnosticKind::UsesOnPure => {
                help = Some("remove it".to_owned());
                (
                    Severity::Error,
                    Some(code::EXTERNAL_USES),
                    "a `pure fn` cannot have a uses clause".to_owned(),
                )
            }
            TypeDiagnosticKind::ExternalUsesNothing => {
                help = Some(
                    "write `pure fn` and remove `uses {}`, or remove `uses {}` if the function reaches the host"
                        .to_owned(),
                );
                (
                    Severity::Warning,
                    Some(code::EXTERNAL_USES_NOTHING),
                    "`uses {}` on an external function is deprecated".to_owned(),
                )
            }
            TypeDiagnosticKind::ExternalUses { function, added } => {
                help = added.as_ref().map(|effect| {
                    format!(
                        "`{effect}` is added to every external function that is not a `pure fn`"
                    )
                });
                (
                    Severity::Error,
                    Some(code::EXTERNAL_USES),
                    format!(
                        "the uses of external function `{function}` can contain only `ProcessHost` and `PageHost`"
                    ),
                )
            }
            TypeDiagnosticKind::EffectWithoutOps { effect } => {
                help = Some(
                    "an effect needs at least one operation; only host effects have none"
                        .to_owned(),
                );
                (
                    Severity::Error,
                    Some(code::EFFECT_WITHOUT_OPS),
                    format!("effect `{effect}` has no operations"),
                )
            }
            TypeDiagnosticKind::SuspendingFnOp { op, call } => {
                let declare = format!("declare `{op}` as a `suspend fn` in the effect");
                let cause = match call {
                    SuspendingCall::Op { effect, op: called } => {
                        help = Some(declare);
                        format!(
                            "operation `{called}` of `{effect}` is a `suspend fn` and may suspend"
                        )
                    }
                    SuspendingCall::External { callee } => {
                        help = Some(declare);
                        format!("external function `{callee}` may suspend")
                    }
                    SuspendingCall::Member { .. } | SuspendingCall::Handler { .. } => {
                        help = Some(declare);
                        suspending_cause(call)
                    }
                    SuspendingCall::For => {
                        help = Some(format!(
                            "{declare}, or write the `for` in a function of its own"
                        ));
                        suspending_cause(call)
                    }
                    SuspendingCall::Fn { callee, effects } => {
                        // Going through a function counts as possibly suspending even if it only
                        // calls fn operations (spec 8.1). With only Async, calling the operation
                        // directly changes nothing, so no hint is given.
                        let ops: Vec<String> = effects
                            .iter()
                            .filter(|e| e.as_str() != "Async")
                            .map(|e| format!("`{e}`"))
                            .collect();
                        help = Some(if ops.is_empty() {
                            declare
                        } else {
                            format!(
                                "{declare}, or call the `fn` operations of {} directly instead of through a function",
                                ops.join(", ")
                            )
                        });
                        let list = quoted_list("effect", "effects", effects);
                        match callee {
                            Some(f) => format!("calling `{f}` may suspend because it uses {list}"),
                            None => format!("this call may suspend because it uses {list}"),
                        }
                    }
                };
                (
                    Severity::Error,
                    Some(code::SUSPENDING_FN_OP),
                    format!("{cause}, but operation `{op}` is not a `suspend fn`"),
                )
            }
            TypeDiagnosticKind::ForSource { found } => {
                help = Some(
                    match found {
                        Ty::List(_) => "write `Seq.from_list(...)` for the elements of a List",
                        _ => {
                            "write a function that takes the capability, like `|out| items(out, ...)`"
                        }
                    }
                    .to_owned(),
                );
                (
                    Severity::Error,
                    Some(code::TYPE_MISMATCH),
                    format!(
                        "type mismatch: expected `fn(use Yield[Y, ()]) -> A`, found `{}`",
                        found.display(cons)
                    ),
                )
            }
            TypeDiagnosticKind::SuspendImpl { op, takes_resume } => {
                let message = if *takes_resume {
                    help = Some(format!(
                        "write `fn {op}` without `resume`, and make what is passed to `resume` \
                         the value of the body"
                    ));
                    format!("the implementation of `{op}` cannot take `resume`")
                } else {
                    help = Some(format!("write `fn {op}`"));
                    format!("the implementation of `{op}` cannot be written `suspend fn`")
                };
                (Severity::Error, Some(code::SUSPEND_IMPL), message)
            }
            TypeDiagnosticKind::SuspendDynHandler { handler, member } => {
                help = Some("remove `suspend`".to_owned());
                (
                    Severity::Error,
                    Some(code::SUSPEND_IMPL),
                    if *member {
                        format!(
                            "the implementation of `{handler}` cannot be written \
                             `suspend dyn handler`"
                        )
                    } else {
                        format!("`dyn handler` `{handler}` cannot be written `suspend`")
                    },
                )
            }
            TypeDiagnosticKind::MissingProvide { is_loop } => {
                if *is_loop {
                    help =
                        Some("bind the value of the loop, and write `provide` after it".to_owned());
                }
                (
                    Severity::Error,
                    Some(code::MISSING_PROVIDE),
                    "this path of `dyn handler` ends without `provide`".to_owned(),
                )
            }
            TypeDiagnosticKind::UsedByName(used) => {
                let out = Diagnostic::used_by_name(used);
                return match span {
                    Some(span) => out.with_span(span),
                    None => out,
                };
            }
            TypeDiagnosticKind::GenericEffectByName(found) => {
                let mut text = found.example.help();
                if let Some(open) = &found.open {
                    text += &format!(", or open a new one: `{open}`");
                }
                help = Some(text);
                note = found.note.map(|note| match note {
                    RewrittenLater::State => TEST_STATE_NOTE.to_owned(),
                    RewrittenLater::Spawn => "the Spawn that `Http.serve` provides to its app is rewritten together with the app, from the next minor version (W5101)".to_owned(),
                });
                (
                    Severity::Warning,
                    Some(code::GENERIC_EFFECT_BY_NAME),
                    format!("using `{}` by name is deprecated", found.effect),
                )
            }
            TypeDiagnosticKind::GenericEffectProvided(found) => {
                help = Some(match &found.instead {
                    ProvidedInstead::Named { name, item } => format!(
                        "name the item, like `{name} = {item}`, and pass `{name}` to what uses it"
                    ),
                    ProvidedInstead::Capability { label: Some(label) } => format!(
                        "pass the capability directly, or declare a label, like `effect Hits of {label}` and write `Hits by ...`"
                    ),
                    ProvidedInstead::Capability { label: None } => {
                        "pass the capability directly instead of providing it by name".to_owned()
                    }
                    ProvidedInstead::LayerParameter => {
                        "take the capability as a parameter of the layer".to_owned()
                    }
                });
                note = found.is_state.then(|| TEST_STATE_NOTE.to_owned());
                (
                    Severity::Warning,
                    Some(code::GENERIC_EFFECT_PROVIDED),
                    format!("providing `{}` by name is deprecated", found.effect),
                )
            }
            TypeDiagnosticKind::TestHandlerWithoutStates { handler } => {
                help = Some(test_handler_help(handler));
                (
                    Severity::Warning,
                    Some(code::TEST_HANDLER_WITHOUT_STATES),
                    format!(
                        "from the next minor version, `{handler}` takes its states as arguments"
                    ),
                )
            }
            TypeDiagnosticKind::ServeWithoutBackground {
                function,
                request,
                errors,
            } => {
                let form = |spawn: &str, errors: &str| {
                    format!(
                        "from the next minor version, write `fn {function}({request}: Request, {spawn}: use Spawn[{errors}, {{ Async, ProcessHost }}])`"
                    )
                };
                help = Some(match errors {
                    Some(errors) => {
                        format!(
                            "{}, and start tasks with `spawn.start`",
                            form("spawn", errors)
                        )
                    }
                    None => form("_spawn", "{}"),
                });
                (
                    Severity::Warning,
                    Some(code::SERVE_WITHOUT_BACKGROUND),
                    "from the next minor version, the app of `Http.serve` takes the capability of its background"
                        .to_owned(),
                )
            }
            TypeDiagnosticKind::NotImmediate {
                effects,
                sets,
                required,
            } => {
                let mut parts = Vec::new();
                if !effects.is_empty() {
                    parts.push(quoted_list("effect", "effects", effects));
                }
                if !sets.is_empty() {
                    parts.push(quoted_list("effect set", "effect sets", sets));
                    help = Some("constrain the effect set with `: Immediate`".to_owned());
                }
                let list = parts.join(" and ");
                let SetBound { param, callee } = required;
                let message =
                    format!("{list} may suspend, but `{param}` of `{callee}` must be `Immediate`");
                (Severity::Error, Some(code::NOT_IMMEDIATE), message)
            }
            TypeDiagnosticKind::NotPure {
                effects,
                caps,
                sets,
                required,
            } => {
                let mut parts = Vec::new();
                if !effects.is_empty() {
                    parts.push(quoted_list("effect", "effects", effects));
                }
                if !caps.is_empty() {
                    parts.push(quoted_list("capability", "capabilities", caps));
                }
                if !sets.is_empty() {
                    parts.push(quoted_list("effect set", "effect sets", sets));
                }
                let list = and_list(&parts);
                let SetBound { param, callee } = required;
                let message =
                    format!("{list} cannot be in `{param}` of `{callee}`, which must be `Pure`");
                if !sets.is_empty() {
                    help = Some("constrain the effect set with `: Pure`".to_owned());
                }
                (Severity::Error, Some(code::NOT_IMMEDIATE), message)
            }
            TypeDiagnosticKind::InfiniteSet { var, set, effects } => {
                let set = if *effects {
                    set.display_uses(cons, &[]).to_string()
                } else {
                    set.display(cons).to_string()
                };
                (
                    Severity::Error,
                    Some(code::INFINITE_TYPE),
                    format!("infinite type: `?e{}` occurs in `{set}`", var.index()),
                )
            }
            TypeDiagnosticKind::SetAsType => (
                Severity::Error,
                Some(code::SET_AS_TYPE),
                "expected a type, found a set: sets can only be passed to set type parameters"
                    .to_owned(),
            ),
            TypeDiagnosticKind::EffectAsType { name } => {
                help = Some(format!(
                    "write `use {name}` for the type of a capability of `{name}`"
                ));
                (
                    Severity::Error,
                    Some(code::EFFECT_AS_TYPE),
                    format!("effect `{name}` cannot be used as a type"),
                )
            }
            TypeDiagnosticKind::SetArgMismatch {
                param,
                ty,
                effects,
                found,
            } => {
                let set = if *effects {
                    "an effect set"
                } else {
                    "an error set"
                };
                help = Some(if *effects {
                    "write an effect or an effect set type parameter".to_owned()
                } else {
                    "write an error or an error set type parameter".to_owned()
                });
                (
                    Severity::Error,
                    Some(code::SET_ARG_MISMATCH),
                    format!("`{param}` of `{ty}` is {set}, found {found}"),
                )
            }
            TypeDiagnosticKind::NotImplemented { ty, trait_name } => (
                Severity::Error,
                Some(code::NOT_IMPLEMENTED),
                format!("type `{ty}` does not implement `{trait_name}`"),
            ),
            TypeDiagnosticKind::NotDerivable { trait_name } => (
                Severity::Error,
                Some(code::NOT_IMPLEMENTED),
                format!(
                    "cannot derive `{trait_name}`: only `Eq`, `Ord`, `Show`, `Encode`, `Decode`, \
                     `ObjectKey` and `Shaped` can be derived"
                ),
            ),
            TypeDiagnosticKind::OpaqueDerive { trait_name, ty } => {
                help = Some(format!(
                    "write `impl {ty}: {trait_name}` that builds the value with a function that checks it"
                ));
                (
                    Severity::Error,
                    Some(code::OPAQUE_DERIVE),
                    format!("cannot derive `{trait_name}` for opaque type `{ty}`"),
                )
            }
            TypeDiagnosticKind::HostDerive { trait_name, ty } => (
                Severity::Error,
                Some(code::OPAQUE_DERIVE),
                format!("cannot derive `{trait_name}` for host type `{ty}`"),
            ),
            TypeDiagnosticKind::ObjectKeyForm { ty, reason } => (
                Severity::Error,
                Some(code::OBJECT_KEY_FORM),
                format!("cannot derive `ObjectKey` for `{ty}`: {reason}"),
            ),
            TypeDiagnosticKind::SupertraitCycle { cycle } => (
                Severity::Error,
                Some(code::SUPERTRAIT_CYCLE),
                format!(
                    "trait `{}` is its own supertrait: {}",
                    cycle[0],
                    cycle
                        .iter()
                        .map(|t| format!("`{t}`"))
                        .collect::<Vec<_>>()
                        .join(" -> ")
                ),
            ),
            TypeDiagnosticKind::DuplicateImpl { ty, trait_name } => (
                Severity::Error,
                Some(code::DUPLICATE_IMPL),
                format!("`{trait_name}` is already implemented for `{ty}`"),
            ),
            TypeDiagnosticKind::OrphanImpl { ty, trait_name } => {
                help = Some(format!(
                    "wrap `{ty}` in a type of this module and implement `{trait_name}` for it"
                ));
                (
                    Severity::Error,
                    Some(code::ORPHAN_IMPL),
                    format!(
                        "`{trait_name}` for `{ty}` can only be implemented in the module of \
                         `{trait_name}` or of `{ty}`"
                    ),
                )
            }
            TypeDiagnosticKind::AmbiguousSelf { trait_name } => (
                Severity::Error,
                Some(code::AMBIGUOUS_SELF),
                format!("cannot infer which impl of `{trait_name}` to use: add a type annotation"),
            ),
            TypeDiagnosticKind::ImplFnParamCount {
                name,
                trait_name,
                expected,
                found,
            } => (
                Severity::Error,
                Some(code::WRONG_COUNT),
                format!(
                    "wrong number of parameters: `{name}` of `{trait_name}` takes {expected}, \
                     found {found}"
                ),
            ),
            TypeDiagnosticKind::SetConstraintOnNonEffect { constraint, param } => (
                Severity::Error,
                Some(code::SET_CONSTRAINT_ON_NON_EFFECT),
                format!(
                    "`{constraint}` can only constrain effect sets, but `{param}` is not used in `uses`"
                ),
            ),
            TypeDiagnosticKind::CapabilityOnSet { param, set } => (
                Severity::Error,
                Some(code::CAPABILITY_ON_SET),
                format!(
                    "`Capability` can only constrain ordinary type parameters, but `{param}` is \
                     used in `{}`",
                    match set {
                        SetKind::Errors => "fails",
                        // A set of capabilities is never written as a type parameter.
                        SetKind::Effects | SetKind::Caps => "uses",
                    }
                ),
            ),
            TypeDiagnosticKind::AutoTraitImpl { trait_name } => (
                Severity::Error,
                Some(code::AUTO_TRAIT_IMPL),
                format!("`{trait_name}` is determined automatically and cannot be implemented"),
            ),
            TypeDiagnosticKind::DivertOperand { found } => {
                note = Some(OPTION_ERROR_OPERATORS_NOTE.to_owned());
                (
                    Severity::Error,
                    Some(code::DIVERT_OPERAND),
                    format!("cannot apply `!` to value of type {}", show(found)),
                )
            }
            TypeDiagnosticKind::RejoinNothing { errors } => {
                note = Some(OPTION_ERROR_OPERATORS_NOTE.to_owned());
                help = errors
                    .first()
                    .map(|e| format!("to convert `{e}` into `Result`, write `?{e}?`"));
                let set = if errors.is_empty() {
                    "{}".to_owned()
                } else {
                    errors.join(" | ")
                };
                (
                    Severity::Error,
                    Some(code::REJOIN_NOTHING),
                    format!("no error in `fails {set}` can be escaped with `?`"),
                )
            }
            TypeDiagnosticKind::RejoinUnraised { error } => {
                note = Some(OPTION_ERROR_OPERATORS_NOTE.to_owned());
                (
                    Severity::Warning,
                    Some(code::UNRAISED_ERROR),
                    format!("error `{error}` is never raised here"),
                )
            }
            TypeDiagnosticKind::ResultNotError { found } => {
                note = Some(OPTION_ERROR_OPERATORS_NOTE.to_owned());
                (
                    Severity::Error,
                    Some(code::NOT_AN_ERROR),
                    format!(
                        "expected an error type as the second type argument of `Result`, found {}",
                        show(found)
                    ),
                )
            }
            TypeDiagnosticKind::PublicAbsence {
                error,
                decl,
                returns,
            } => {
                note = Some(OPTION_ERROR_OPERATORS_NOTE.to_owned());
                help = Some(
                    if *returns {
                        "return `Option`, or turn it into a named error with `escape`"
                    } else {
                        "turn it into a named error with `escape`"
                    }
                    .to_owned(),
                );
                (
                    Severity::Warning,
                    Some(code::PUBLIC_ABSENCE),
                    format!("error `{error}` is in the public signature of `{decl}`"),
                )
            }
        };
        let mut out = Diagnostic::new(severity, message);
        if let Some(code) = code {
            out = out.with_code(code);
        }
        if let Some(span) = span {
            out = out.with_span(span);
        }
        if let Some((at, message)) = label {
            out = out.with_label(at, message);
        }
        if let Some(note) = note {
            out = out.with_note(note);
        }
        if let TypeDiagnosticKind::DefaultsNotEnabled { .. } = &diagnostic.kind {
            out = out.without_feature(emela_syntax::DEFAULT_ARGUMENTS);
        }
        // Besides the note that says where the effect comes from.
        if let TypeDiagnosticKind::UnhandledEffects {
            context: EffectContext::DefaultValue,
            ..
        } = &diagnostic.kind
        {
            out = out.from_experimental_feature(emela_syntax::DEFAULT_ARGUMENTS);
        }
        if let Some(help) = help {
            out = out.with_help(help);
        }
        out
    }
}

/// The help of E3201 and E4301 in the arguments of a layer item (`[effect.layer]`).
fn layer_arg_help(arg: &emela_types::LayerArg) -> String {
    format!(
        "the arguments in a layer must be pure; take the value as a parameter of `{}`, or list `{}` after the layer: `with {}, {}(...) {{ ... }}`",
        arg.layer, arg.handler, arg.layer_item, arg.handler
    )
}

/// Lists names as `` `a` `` or `` fields `a`, `b` ``. Four or more show the first three and
/// `and N more`.
fn quoted_list(one: &str, many: &str, names: &[SmolStr]) -> String {
    match names {
        [only] => format!("{one} `{only}`"),
        _ => {
            let shown: Vec<String> = names.iter().take(3).map(|n| format!("`{n}`")).collect();
            let mut list = shown.join(", ");
            if names.len() > 3 {
                list.push_str(&format!(" and {} more", names.len() - 3));
            }
            format!("{many} {list}")
        }
    }
}

/// `a`, `a and b`, `a, b and c`.
pub(super) fn and_list(items: &[String]) -> String {
    joined(items, "and")
}

/// `a`, `a or b`, `a, b or c`.
pub(super) fn or_list(items: &[String]) -> String {
    joined(items, "or")
}

fn joined(items: &[String], word: &str) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} {word} {last}", init.join(", ")),
    }
}

/// The help of a handler member that has to be opened as an item of `with`, which takes a variable
/// only. `item` writes it with what the member is opened through.
fn open_as_item(effect: &str, through: &OpenedThrough, item: impl Fn(&str) -> String) -> String {
    match through {
        OpenedThrough::Effect => item(effect),
        OpenedThrough::Variable(name) => item(name),
        OpenedThrough::Expr => format!(
            "bind the capability to a variable, and {}",
            item(&emela_resolve::alias_name(effect))
        ),
    }
}

/// Why a call may suspend, for E4303 (spec 8.1).
fn suspending_cause(call: &SuspendingCall) -> String {
    match call {
        SuspendingCall::Op { effect, op } => {
            format!("operation `{op}` of `{effect}` is a `suspend fn` and may suspend")
        }
        SuspendingCall::External { callee } => format!("external function `{callee}` may suspend"),
        SuspendingCall::For => "this `for` may suspend".to_owned(),
        SuspendingCall::Member {
            effect,
            member,
            is_dyn,
        } => {
            let form = if *is_dyn { "dyn handler" } else { "handler" };
            format!("handler member `{member}` of `{effect}` is a `suspend {form}` and may suspend")
        }
        SuspendingCall::Handler {
            handler,
            release,
            is_dyn,
        } => {
            let part = match (release, is_dyn) {
                (true, _) => "release",
                (false, true) => "setup",
                (false, false) => "init",
            };
            format!("the {part} of handler `{handler}` may suspend")
        }
        SuspendingCall::Fn { callee, effects } => {
            let list = quoted_list("effect", "effects", effects);
            match callee {
                Some(f) => format!("calling `{f}` may suspend because it uses {list}"),
                None => format!("this call may suspend because it uses {list}"),
            }
        }
    }
}

/// The entry of a launch that `context` stands for, as named in the note of E4301 for a host
/// effect (`[effect.host]`). `None` for a context that is not an entry.
fn host_entry(context: &EffectContext) -> Option<String> {
    match context {
        EffectContext::Main => Some("`main`".to_owned()),
        EffectContext::Test { .. } => Some("the test runner".to_owned()),
        // An entry adapter. A fn made by `@entry` has these too, but an error in it is reported as
        // E5105 instead (`emela_types::export`).
        EffectContext::Export { name, hosts } if !hosts.is_empty() => Some(format!("`{name}`")),
        EffectContext::Export { .. } => Some("the host of an exported function".to_owned()),
        EffectContext::DefaultValue
        | EffectContext::Declared
        | EffectContext::Const
        | EffectContext::LayerArg(_) => None,
    }
}

impl Diagnostic {
    /// E4301 in what a `provide` implements, and W4003 (`[effect.dyn-handler]`).
    fn used_by_name(used: &UsedByName) -> Self {
        let part = match &used.part {
            HandlerBodyPart::Operation(op) => format!("operation `{op}`"),
            HandlerBodyPart::Init(member) => format!("the `init` of `{member}`"),
            HandlerBodyPart::Setup(member) => format!("the setup of `{member}`"),
            HandlerBodyPart::Release(member) => format!("the `release` of `{member}`"),
        };
        let effects: Vec<String> = used.effects.iter().map(|e| format!("`{e}`")).collect();
        let message = format!("{part} uses {} by name", effects.join(", "));
        let out = if used.deprecated {
            Diagnostic::warning(message).with_code(code::HANDLER_USES_BY_NAME)
        } else {
            Diagnostic::error(message).with_code(code::UNDECLARED_EFFECTS)
        };
        let bind_in = BindIn {
            handler: used.handler.clone(),
            is_dyn: used.is_dyn,
        };
        let effect = &used.provide;
        if used.is_generic {
            let handler = &used.handler;
            let name = effect.split('[').next().unwrap_or(effect);
            let form = if used.is_dyn {
                format!("take a capability as a parameter of `{handler}`")
            } else {
                format!("make `{handler}` a `dyn handler`, and take a capability as a parameter")
            };
            return out.with_help(format!(
                "{form}, like `x: use {effect}`, or open a handler of `{name}` as a named item around its `provide`"
            ));
        }
        let out = out.with_help(bind_before_provide(&bind_in, "x", effect));
        if !used.through {
            return out;
        }
        out.with_help(format!(
            "then provide it by name where it is needed: `with {effect} by x {{ ... }}`"
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{Input, MemoryFiles, Typecheck, check, render};

    #[test]
    fn layer_parameters_and_member_diagnostics() {
        let src = r#"error Boom

effect ReadFile {
  fn read() -> String
}

effect Files {
  handler Open(path: String): ReadFile
}

handler FixedRead: ReadFile {
  fn read() { "x" }
}

fn failing() -> String fails Boom {
  fail Boom
}

layer Untyped(db_url) {
  FixedRead
}

layer AppBase {
  FixedRead
}

layer AppLive(db_url: String, kv: String) {
  Files.Open(path: db_url)
}

layer DupWithMember {
  FixedRead
  Files.Open(path: "a")
}

layer DupMemberTwice {
  Files.Open(path: "a")
  Files.Open(path: "b")
}

layer MissingMemberArgs {
  Files.Open
}

layer ImpureArg {
  Files.Open(path: failing())
}

fn f() {
  u = "a"
  with AppLive { () }
  with AppBase(u) { () }
  with AppLive(db_url: u, kv: u, ..u) { () }
}
"#;
        let files = MemoryFiles::new([("main.emel", src)]);
        let input = Input::resolve(&files, Path::new("main.emel")).expect("input resolves");
        let (analysis, _) = check(&files, &input, &mut Typecheck::default());
        let rendered = render(&analysis.diagnostics, &analysis.sources, false);
        assert!(
            rendered.contains("error[E3006]: parameter `db_url` of layer `Untyped` needs a type"),
            "missing E3006:\n{rendered}"
        );
        assert!(
            rendered.contains("error[E4104]: layer `AppLive` needs arguments"),
            "missing E4104 MissingLayerArgs:\n{rendered}"
        );
        assert!(
            rendered.contains("= help: write `AppLive(db_url: ..., kv: ...)`"),
            "missing E4104 help:\n{rendered}"
        );
        assert!(
            rendered.contains("error[E4104]: layer `AppBase` takes no arguments"),
            "missing E4104 UnexpectedInitArgs:\n{rendered}"
        );
        assert!(
            rendered.contains("error[E4104]: handler member `Open` needs arguments"),
            "missing E4104 MissingMemberArgs:\n{rendered}"
        );
        assert!(
            rendered.contains("error[E2111]: layer `AppLive` cannot be updated"),
            "missing E2111:\n{rendered}"
        );
        assert!(
            rendered.contains("error[E4102]: effect `ReadFile` is provided by both `FixedRead` and `Files.Open` in layer `DupWithMember`"),
            "missing E4102 DupWithMember:\n{rendered}"
        );
        assert!(
            rendered.contains("error[E4102]: handler member `Files.Open` appears more than once in layer `DupMemberTwice`"),
            "missing E4102 DupMemberTwice:\n{rendered}"
        );
        assert!(
            rendered.contains("take the value as a parameter of `ImpureArg`, or list `Files.Open` after the layer: `with ImpureArg(), Files.Open(...) { ... }`"),
            "missing updated E3201 help:\n{rendered}"
        );
    }
}
