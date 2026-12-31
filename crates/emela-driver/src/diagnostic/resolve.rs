//! Diagnostics of emela-resolve: the module tree (file and module names, imports) and name
//! resolution.

use std::path::Path;

use emela_resolve::{BindIn, DiagnosticKind, EffectItemHelp, NameError, NotTail};
use line_index::TextRange;

use super::{Diagnostic, Location, Severity, Span};
use crate::diagnostic::code;
use crate::source::SourceDb;

/// How the uses of a Deferred are written with a Queue (E2115, `[task.queue]`).
const DEFERRED_HELP: &str = "use a `Queue(capacity: 1)`: `try_offer` for `complete` and `take` for \
                             `await`; for a stop signal, `close`, and `is_closed` at each step";

/// The help of E4301 and E4404 for code that cannot use `effect` by name
/// (`[effect.dyn-handler]`): `effect` is bound to `name` before the `provide` of the top-level
/// handler.
pub(super) fn bind_before_provide(bind_in: &BindIn, name: &str, effect: &str) -> String {
    let BindIn { handler, is_dyn } = bind_in;
    let item = format!("`with {name} = {effect} {{ provide {{ ... }} }}`");
    if *is_dyn {
        format!("bind it in `{handler}` before its `provide`: {item}")
    } else {
        format!("make `{handler}` a `dyn handler` and bind it before its `provide`: {item}")
    }
}

impl Diagnostic {
    /// Points to a file by ID if its path is in the source table, otherwise keeps the path.
    pub fn from_resolve(diagnostic: &emela_resolve::Diagnostic, sources: &SourceDb) -> Self {
        let location = match (sources.file_id(&diagnostic.file), diagnostic.range) {
            (Some(file), Some(range)) => Location::Span(Span::new(file, range)),
            (Some(file), None) => Location::File(file),
            (None, _) => Location::Path(diagnostic.file.clone()),
        };
        let display = |path: &Path| format!("`{}`", sources.display_path(path));
        let (code, message) = match &diagnostic.kind {
            DiagnosticKind::InvalidFileName { name, error } => (
                code::NOT_A_MODULE_NAME,
                format!(
                    "file name `{name}` cannot be a module name: {}",
                    name_error(error)
                ),
            ),
            DiagnosticKind::InvalidDirName { name, error } => (
                code::NOT_A_MODULE_NAME,
                format!(
                    "directory name `{name}` cannot be a module name: {}",
                    name_error(error)
                ),
            ),
            DiagnosticKind::ReservedModuleName { name } => (
                code::RESERVED_MODULE_NAME,
                format!("module name `{name}` is reserved"),
            ),
            // Paths in the message are relative to the base, like the diagnostic's location.
            DiagnosticKind::DuplicateModule { name, first } => (
                code::DUPLICATE_MODULE,
                format!(
                    "duplicate module `{name}` (already defined by {})",
                    display(first)
                ),
            ),
            // `Std.Fiber` was removed when tasks replaced fibers (`[task]`).
            DiagnosticKind::UndefinedModule { name, .. } if name.to_string() == "Std.Fiber" => {
                return Diagnostic::error(format!("undefined module `{name}`"))
                    .with_code(code::UNDEFINED_MODULE)
                    .with_help("`Std.Fiber` was replaced by `Std.Task` (`[task]`)")
                    .at(location);
            }
            // Removed: `[task.queue]`.
            DiagnosticKind::UndefinedModule { name, .. } if name.to_string() == "Std.Deferred" => {
                return Diagnostic::error("Deferred was replaced by Queue".to_owned())
                    .with_code(code::RENAMED_IN_STD)
                    .with_help(DEFERRED_HELP)
                    .at(location);
            }
            // It exists for the bundled core and std only (`[module.resolution]`).
            DiagnosticKind::UndefinedModule { name, .. } if name.is_under_rootstock() => {
                return Diagnostic::error(format!("undefined module `{name}`"))
                    .with_code(code::UNDEFINED_MODULE)
                    .with_note("the modules under `Rootstock` are only for the standard library")
                    .at(location);
            }
            DiagnosticKind::UndefinedModule { name, needs_markup } => {
                let out = Diagnostic::error(format!("undefined module `{name}`"))
                    .with_code(code::UNDEFINED_MODULE)
                    .at(location);
                return if *needs_markup {
                    out.without_feature(emela_syntax::MARKUP)
                } else {
                    out
                };
            }
            DiagnosticKind::TestOnlyModule { name } => {
                return Diagnostic::error(format!(
                    "`{name}` can only be imported under `test/`"
                ))
                .with_code(code::TEST_ONLY_MODULE)
                .with_note(
                    "the test root and [dev-dependencies] are only for the tests; move the tests that use it under test/ (13.1)",
                )
                .at(location);
            }
            DiagnosticKind::ImportCycle { modules } => {
                let message = match modules.as_slice() {
                    [only] => format!("module `{only}` imports itself"),
                    _ => {
                        let mut cycle: Vec<String> =
                            modules.iter().map(ToString::to_string).collect();
                        cycle.push(modules[0].to_string());
                        format!("import cycle: {}", cycle.join(" → "))
                    }
                };
                (code::IMPORT_CYCLE, message)
            }
            DiagnosticKind::Io { message } => (
                code::CANNOT_READ,
                format!("cannot read directory: {message}"),
            ),
            _ => return Diagnostic::from_name_resolution(diagnostic, location),
        };
        Diagnostic::error(message).with_code(code).at(location)
    }

    /// Name resolution diagnostics (declarations, imports, names in expressions): E2101 to
    /// E2109, W2101 to W2102.
    fn from_name_resolution(diagnostic: &emela_resolve::Diagnostic, location: Location) -> Self {
        let first_here = |first: &Option<TextRange>| match (&location, first) {
            (Location::Span(span), Some(range)) => Some(Span::new(span.file, *range)),
            _ => None,
        };
        let mut label = None;
        let mut help = None;
        let mut note = None;
        let (severity, code, message) = match &diagnostic.kind {
            DiagnosticKind::UndefinedName {
                name,
                expected,
                suggestion,
            } => {
                help = suggestion.as_ref().map(|s| format!("did you mean `{s}`?"));
                (
                    Severity::Error,
                    code::UNDEFINED_NAME,
                    format!("cannot find {} `{name}` in this scope", expected.describe()),
                )
            }
            DiagnosticKind::ItemNameInItems { name } => {
                help = Some(format!(
                    "the items of a `with` are evaluated outside it: bind `{name}` in an outer `with`"
                ));
                (
                    Severity::Error,
                    code::UNDEFINED_NAME,
                    format!("cannot find value `{name}` in this scope"),
                )
            }
            DiagnosticKind::EffectAsItem {
                name,
                found,
                help: write,
            } => {
                help = Some(match write {
                    EffectItemHelp::Handler => {
                        format!("list a handler of `{name}`, or write `{name} by ...`")
                    }
                    EffectItemHelp::Label(base) => {
                        format!("write `{base} by {name}` to make `{name}` serve `{base}`")
                    }
                    EffectItemHelp::Host => format!("only the host provides `{name}`"),
                });
                (
                    Severity::Error,
                    code::WRONG_KIND_OF_NAME,
                    format!("expected handler or layer, found {found} `{name}`"),
                )
            }
            DiagnosticKind::HostEffectProvided { name, found } => {
                help = Some(format!("only the host provides `{name}`"));
                (
                    Severity::Error,
                    code::WRONG_KIND_OF_NAME,
                    format!("expected an effect or a label, found {found} `{name}`"),
                )
            }
            DiagnosticKind::LabelAsCapability { name, base } => {
                help = Some(format!("write `use {base}`"));
                (
                    Severity::Error,
                    code::WRONG_KIND_OF_NAME,
                    format!("expected an effect, found label `{name}`"),
                )
            }
            DiagnosticKind::UndefinedMember {
                name,
                owner,
                owner_kind,
                suggestion,
            } => {
                help = suggestion.as_ref().map(|s| format!("did you mean `{s}`?"));
                (
                    Severity::Error,
                    code::UNDEFINED_MEMBER,
                    format!("{owner_kind} `{owner}` has no `{name}`"),
                )
            }
            DiagnosticKind::VariantOfHiddenEnum {
                name,
                module,
                enum_name,
                write,
                prelude,
            } => {
                help = Some(if *prelude {
                    format!("write `{write}`")
                } else {
                    format!("the enum `{enum_name}` has a variant `{name}`; write `{write}`")
                });
                (
                    Severity::Error,
                    code::UNDEFINED_MEMBER,
                    format!("module `{module}` has no `{name}`"),
                )
            }
            DiagnosticKind::AmbiguousVariant {
                name,
                enums,
                qualifier,
            } => {
                let prefix = qualifier
                    .as_ref()
                    .map(|q| format!("{q}."))
                    .unwrap_or_default();
                let forms: Vec<String> = enums
                    .iter()
                    .map(|e| format!("`{prefix}{e}.{name}`"))
                    .collect();
                help = Some(format!("write {}", super::types::or_list(&forms)));
                let enums: Vec<String> = enums.iter().map(|e| format!("`{e}`")).collect();
                (
                    Severity::Error,
                    code::AMBIGUOUS_VARIANT,
                    format!(
                        "ambiguous variant `{name}`: a variant of {}",
                        super::types::and_list(&enums)
                    ),
                )
            }
            DiagnosticKind::Duplicate { name, first } => {
                label =
                    first_here(first).map(|span| (span, format!("`{name}` is first defined here")));
                (
                    Severity::Error,
                    code::DUPLICATE_DEFINITION,
                    format!("`{name}` is defined more than once"),
                )
            }
            DiagnosticKind::Private { name, module } => (
                Severity::Error,
                code::PRIVATE_ITEM,
                format!("`{name}` is private to module `{module}`"),
            ),
            DiagnosticKind::OpaqueConstruction { name, module } => {
                help = Some(format!(
                    "`{name}` is opaque: use the functions of module `{module}` to make one"
                ));
                (
                    Severity::Error,
                    code::OPAQUE_OUTSIDE_MODULE,
                    format!("cannot construct opaque `{name}` outside module `{module}`"),
                )
            }
            DiagnosticKind::OpaquePattern { name, module } => (
                Severity::Error,
                code::OPAQUE_OUTSIDE_MODULE,
                format!("cannot match on opaque `{name}` outside module `{module}`"),
            ),
            DiagnosticKind::WrongKind {
                name,
                expected,
                found,
            } => {
                if *found == "effect" && *expected == emela_resolve::Expected::ModuleOrTrait {
                    help = Some(format!(
                        "declare an effect alias `x <- {name}` and call `x.op(...)`"
                    ));
                } else if *found == "module" {
                    help = Some(format!(
                        "`{name}` is a module: qualify the name (`{name}.Name`) or list it in the import (`import ….{name}.{{Name}}`)"
                    ));
                }
                (
                    Severity::Error,
                    code::WRONG_KIND_OF_NAME,
                    format!("expected {}, found {found} `{name}`", expected.describe()),
                )
            }
            DiagnosticKind::Ambiguous { name } => (
                Severity::Error,
                code::AMBIGUOUS_NAME,
                format!("`{name}` refers to both a module and a trait"),
            ),
            DiagnosticKind::SelfOutside { self_type } => {
                let message = if *self_type {
                    "`Self` can only be used in traits and impls"
                } else {
                    "`self` can only be used in handlers, impls, and traits"
                };
                (Severity::Error, code::SELF_OUTSIDE, message.to_owned())
            }
            DiagnosticKind::MisplacedProvide => {
                let message = emela_resolve::MISPLACED_PROVIDE.to_owned();
                (Severity::Error, code::MISPLACED_PROVIDE, message)
            }
            DiagnosticKind::DynHandlerValue { handler } => {
                help = Some(format!(
                    "open it as an item of `with`: `with {handler}(...) {{ ... }}`"
                ));
                (
                    Severity::Error,
                    code::MEMBER_OUTSIDE_INIT,
                    format!("`dyn handler` `{handler}` can only be opened in `with`"),
                )
            }
            DiagnosticKind::SecondRelease => {
                let message = emela_resolve::SECOND_RELEASE.to_owned();
                (Severity::Error, code::SECOND_RELEASE, message)
            }
            DiagnosticKind::DeprecatedHandler { form, head, .. } => {
                use emela_resolve::DeprecatedForm::*;
                help = Some(match form {
                    EmptyParens | Member => format!("write `{head}`"),
                    Init { release: false } | Fields { release: false } => {
                        format!("write `{head}`, with the operations in its `provide`")
                    }
                    Init { release: true } | Fields { release: true } | Release => format!(
                        "write `{head}`, with the operations and the `release` in its `provide`"
                    ),
                });
                (
                    Severity::Warning,
                    code::DEPRECATED_HANDLER,
                    diagnostic.kind.to_string(),
                )
            }
            DiagnosticKind::SelfValueOutside => {
                help = Some(
                    "inside a handler's `init`, `Self(...)` constructs that handler".to_owned(),
                );
                (
                    Severity::Error,
                    code::SELF_OUTSIDE,
                    "`Self` can only be used as a value in the `init` of a handler".to_owned(),
                )
            }
            DiagnosticKind::SelfOutsideInit {
                handler,
                setup,
                parens,
                member,
                owner,
            } => {
                let args = if *parens { "(...)" } else { "" };
                // A member is no name of its own: it is opened through its effect.
                help = Some(match owner {
                    _ if *setup => {
                        "a `dyn handler` makes its value with `provide { ... }`, not with `Self`"
                            .to_owned()
                    }
                    Some(owner) => format!(
                        "use `with {owner}.{handler}{args} {{ ... }}`; `init` and `release` run there"
                    ),
                    None if *member => format!(
                        "open `{handler}` in `with`, through its effect or a capability of it; `init` and `release` run there"
                    ),
                    None => format!(
                        "use `with {handler}{args} {{ ... }}`; `init` and `release` run there"
                    ),
                });
                (
                    Severity::Error,
                    code::HANDLER_CTOR_OUTSIDE_INIT,
                    format!("handler `{handler}` can only be constructed in its own `init`"),
                )
            }
            DiagnosticKind::UseExpression { effect, rewrite } => {
                help = Some(match rewrite {
                    emela_resolve::UseRewrite::InPlace { alias, op } => format!(
                        "write `{alias} <- {effect}` before the statement, and call `{alias}.{op}` here"
                    ),
                    emela_resolve::UseRewrite::Binding { alias } => {
                        format!("write `{alias} <- {effect}`")
                    }
                    emela_resolve::UseRewrite::Argument => {
                        format!("write `x <- {effect}` before the call, and pass `x`")
                    }
                    emela_resolve::UseRewrite::Named { name } => format!(
                        "write `{name} <- {effect}`, or bind it: `with {name} = {effect} {{ ... }}`"
                    ),
                    emela_resolve::UseRewrite::Capability(example) => example.help(),
                });
                (
                    Severity::Error,
                    code::USE_EXPRESSION,
                    format!("`use {effect}` cannot be written as an expression"),
                )
            }
            DiagnosticKind::Renamed { old, new } => {
                help = Some(format!("write `{new}`"));
                (
                    Severity::Error,
                    code::RENAMED_IN_STD,
                    format!("`{old}` was renamed `{new}`"),
                )
            }
            DiagnosticKind::EffectAliasAsValue { name, effect } => {
                help = Some(format!(
                    "to pass the capability that provides `{effect}`, bind it: `with {name} = {effect} {{ ... }}`"
                ));
                (
                    Severity::Error,
                    code::EFFECT_ALIAS_MISUSE,
                    format!(
                        "`{name}` is an effect alias, not a value: only `{name}.op(...)`, `{name}.op` and an argument `f({name})` can be written"
                    ),
                )
            }
            DiagnosticKind::MemberThroughEffectAlias {
                alias,
                effect,
                written,
                member,
                bind_in,
            } => {
                help = Some(match bind_in {
                    Some(bind_in) => bind_before_provide(bind_in, alias, written),
                    None => format!("open it through the effect: `x = {effect}.{member}(...)`"),
                });
                (
                    Severity::Error,
                    code::EFFECT_ALIAS_MISUSE,
                    format!(
                        "handler member `{member}` cannot be opened through effect alias `{alias}`"
                    ),
                )
            }
            DiagnosticKind::HandlerNameAsValue { handler, update } => {
                help = Some(match update {
                    Some(update) => format!("write `Self` with every field, as in `{update}`"),
                    None => format!("write `Self` in place of `{handler}`"),
                });
                (
                    Severity::Error,
                    code::HANDLER_NAME_AS_VALUE,
                    format!("the value of `{handler}` is made with `Self`"),
                )
            }
            DiagnosticKind::HandlerNamePattern { handler, field } => {
                help = Some(format!("read the fields with `.`, as in `self.{field}`"));
                (
                    Severity::Error,
                    code::HANDLER_NAME_PATTERN,
                    format!("handler `{handler}` cannot be matched by its name"),
                )
            }
            DiagnosticKind::SelfUpdate => {
                help = Some("`Self` constructs a handler from its fields only".to_owned());
                (
                    Severity::Error,
                    code::INVALID_UPDATE_TARGET,
                    "cannot update `Self` with `..`".to_owned(),
                )
            }
            DiagnosticKind::EffectAsType { name, capability } => {
                help = Some(format!(
                    "write `use {capability}` for the type of a capability of `{capability}`"
                ));
                (
                    Severity::Error,
                    code::EFFECT_AS_TYPE,
                    format!("effect `{name}` cannot be used as a type"),
                )
            }
            DiagnosticKind::InvalidUpdateTarget { name, found } => {
                if !matches!(*found, "handler" | "layer") {
                    help = Some(
                        "only a type, an error, or a handler with fields (one constructor) can be updated"
                            .to_owned(),
                    );
                }
                let message = match name {
                    Some(name) if matches!(*found, "handler" | "layer") => {
                        format!("{found} `{name}` cannot be updated")
                    }
                    Some(name) => format!("cannot update {found} `{name}` with `..`"),
                    None => format!("cannot update an {found} with `..`"),
                };
                (Severity::Error, code::INVALID_UPDATE_TARGET, message)
            }
            DiagnosticKind::PositionalInUpdate => (
                Severity::Error,
                code::POSITIONAL_IN_UPDATE,
                "fields to update must be named: `field: value`".to_owned(),
            ),
            DiagnosticKind::IntrinsicOutsideCore => {
                help = Some("use `@external` to bind a host function".to_owned());
                (
                    Severity::Error,
                    code::INTRINSIC_OUTSIDE_CORE,
                    "`@intrinsic` can only be used in the bundled sources".to_owned(),
                )
            }
            DiagnosticKind::MisplacedIntrinsic => (
                Severity::Error,
                code::MISPLACED_INTRINSIC,
                "`@intrinsic` can only be used on a function without a body".to_owned(),
            ),
            DiagnosticKind::DuplicateBinding { name, first } => {
                label =
                    first_here(first).map(|span| (span, format!("`{name}` is first bound here")));
                (
                    Severity::Error,
                    code::DUPLICATE_BINDING,
                    format!("`{name}` is bound more than once in the same pattern"),
                )
            }
            DiagnosticKind::ShadowedByTypeParam { name } => (
                Severity::Warning,
                code::SHADOWED_BY_TYPE_PARAM,
                format!("type parameter `{name}` shadows an outer definition"),
            ),
            DiagnosticKind::ShadowsPrelude { name } => (
                Severity::Warning,
                code::SHADOWS_PRELUDE,
                format!("`{name}` shadows the prelude's `{name}`"),
            ),
            // Without the feature the grammar has no postfix `!` or `?`: the statement was
            // expected to end before it (E1109, `[intro.experimental]`).
            DiagnosticKind::RejoinNotError { name, found } => {
                note = Some(crate::diagnostic::OPTION_ERROR_OPERATORS_NOTE.to_owned());
                (
                    Severity::Error,
                    code::WRONG_KIND_OF_NAME,
                    format!("expected an error, found {found} `{name}`"),
                )
            }
            DiagnosticKind::DisabledOperator { op } => {
                let feature = emela_resolve::OPTION_ERROR_OPERATORS;
                help = Some(format!(
                    "enable it with `{feature} = true` in the `[experimental]` of `Pome.toml`, \
                     or with `--experimental-{feature}`"
                ));
                note = Some(crate::diagnostic::OPTION_ERROR_OPERATORS_NOTE.to_owned());
                (
                    Severity::Error,
                    emela_syntax::DiagnosticCode::ExpectedStatementEnd.as_str(),
                    format!("postfix `{op}` is an experimental operator"),
                )
            }
            DiagnosticKind::BreakOutsideFor { in_function } => {
                if *in_function {
                    help = Some(
                        "an anonymous function, a local fn and the right side of `<-` are \
                         functions of their own; a `break` in them does not reach the `for` outside"
                            .to_owned(),
                    );
                }
                (
                    Severity::Error,
                    code::BREAK_OUTSIDE_FOR,
                    "`break` is only allowed inside `for`".to_owned(),
                )
            }
            DiagnosticKind::ImplHead { head } => (
                Severity::Error,
                code::IMPL_HEAD,
                format!("impl head must be a type with distinct type parameters: `{head}`"),
            ),
            DiagnosticKind::TypeAsLoopInit { name, found, param } => {
                help = Some(emela_syntax::loop_init_type_help(param));
                (
                    Severity::Error,
                    code::WRONG_KIND_OF_NAME,
                    format!("expected constructor, found {found} `{name}`"),
                )
            }
            DiagnosticKind::LoopCallNotTail { name, reason, at } => {
                label = first_here(&Some(*at)).map(|span| (span, why_not_tail(reason)));
                if matches!(reason, NotTail::Divert | NotTail::Rejoin { .. }) {
                    note = Some(crate::diagnostic::OPTION_ERROR_OPERATORS_NOTE.to_owned());
                }
                (
                    Severity::Error,
                    code::LOOP_CALL_NOT_TAIL,
                    format!("call to `{name}` is not in tail position"),
                )
            }
            DiagnosticKind::LoopAsValue { name } => (
                Severity::Error,
                code::LOOP_AS_VALUE,
                format!("loop `{name}` can only be called"),
            ),
            DiagnosticKind::FnNamedLikeField { name, ty } => (
                Severity::Error,
                code::FN_NAMED_LIKE_FIELD,
                format!("function `{name}` has the same name as a field of `{ty}`"),
            ),
            _ => unreachable!("module and import graph diagnostics are handled by from_resolve"),
        };
        let mut out = Diagnostic::new(severity, message)
            .with_code(code)
            .at(location);
        if let Some((span, message)) = label {
            out = out.with_label(span, message);
        }
        if let Some(note) = note {
            out = out.with_note(note);
        }
        if let Some(help) = help {
            out = out.with_help(help);
        }
        out
    }
}

/// The English message for emela-resolve's `NameError`.
fn name_error(error: &NameError) -> String {
    match error {
        NameError::NotSnakeCase => "not lower snake_case".to_owned(),
        NameError::NotTypeName { converted } => {
            format!("the converted name `{converted}` is not a valid type name")
        }
    }
}

/// Why a position is not a tail position (`[fn.loop]`), as the label at the construct that makes
/// it so. Shared by E3111 and W3102.
pub(crate) fn why_not_tail(reason: &NotTail) -> String {
    match reason {
        NotTail::Operator(op) => format!("`{op}` is applied to its result"),
        NotTail::Argument => "its result is an argument of this call".to_owned(),
        NotTail::LoopInit => "its result is an initial value of this loop".to_owned(),
        NotTail::Binding => "its result is bound here".to_owned(),
        NotTail::LaterStatement => "this statement runs after it".to_owned(),
        NotTail::EscapeTarget => "the arms of this `escape` can run after it".to_owned(),
        NotTail::Divert => "postfix `!` matches on its result".to_owned(),
        NotTail::Rejoin { named: false } => {
            "it is inside the target of the escape that this `?` stands for".to_owned()
        }
        NotTail::Rejoin { named: true } => {
            "it is inside the target of the escape that this `?T?` stands for".to_owned()
        }
        NotTail::WithBody => "the body of a `with` is not in tail position".to_owned(),
        NotTail::AliasArgument(alias) => format!(
            "`{alias}` is an effect alias: a call that takes one as an argument is in the body of a `with`, which is not in tail position"
        ),
        NotTail::Lambda => "it is inside this anonymous function".to_owned(),
        NotTail::LocalFn => "it is inside this local function".to_owned(),
        NotTail::Loop(inner) => format!("it is inside loop `{inner}`"),
        NotTail::Used => "its result is used here".to_owned(),
    }
}
