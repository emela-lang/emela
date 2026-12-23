# emela.types

The port of `crates/emela-types`: type inference (Hindley-Milner with `fails` and `uses` sets),
trait resolution, match exhaustiveness and the capabilities that values hold. It reads the HIR of
[[emela.resolve.hir.Program]] and produces [[emela.types.ProgramTypes]]: the declared and inferred
types of every definition, the types of expressions, patterns and locals, the tables lowering
needs, and the diagnostics.

```blood
let types = emela.types.check_program_with(program, emela.types.CheckOptions { entry, main, tests })
for def in program.defs.ids() {
    if types.sigs.get(def) is .Some(sig) {
        out.push("${program.def(def).name}: ${sig.scheme.display(types.ty_table.cons)}\n")
    }
}
for d in types.diags {
    out.push(d.kind.debug())   // the Rust `{:?}`
}
```

The whole crate is one namespace, `emela.types`, as the Rust crate re-exports its public items at
its root. The Rust module tree is kept as files (`decl/lower.rs` is `decl/lower.blood`, ...). A
free function whose Rust name several modules use takes the module's name as a prefix
(`check::export::check` is `export_check`, `body::refs::mentions_bound` is `refs_mentions_bound`).

## The public API that `emela-core`, `emela-lsp` and `emela-driver` use

Everything below is `pub` in `emela.types`; ids are `emela.resolve.hir.*`.

- Checking: `check_program(program) -> ProgramTypes`, `check_program_with(program, options)`,
  `CheckOptions { entry: Option<ModuleId> = .None, main: Option<DefId> = .None, tests: Vec<DefId> = [] }`
  (`CheckOptions {}` is the Rust `default()`), `body_refs(program, def) -> Vec<(DefId, Span)>`,
  `methods_of(program, types, module, ty, env: [TyParam]) -> Vec<DefId>`.
- `ProgramTypes`, with the Rust fields: `ty_table: TyTable`, `sigs: Signatures`, `traits: Traits`,
  `diags: Vec<Diagnostic>`, and the tables as `emela.resolve.ArenaMap`s (index order, as
  `la_arena::ArenaMap`): `exprs`, `pats`, `locals`, `local_owner`, `fields` (values `u64`),
  `calls`, `type_args`, `type_rows`, `generalized_rows`, `generalized_tys`, `pat_fields`, `errors`,
  `effects`, `ops`, `members`, `member_open_withs`, `methods`, `handler_uses`, `handler_fails`,
  `with_handlers`, `layers`, `with_args`, `narrowings`, `layer_args`, `with_ty_args`,
  `layer_ty_args`, `layer_members`, `layer_cap_args`; `bound_item_redirects: Vec<Span>` and
  `self_caps: Set<ExprId>` (the Rust `FxHashSet` is only looked up).
- Exports and entries: `add_entry_exports(mut program, entry) -> Vec<Diagnostic>`,
  `host_exports(program, entry) -> Vec<HostExports>` (`HostExports { def, exports:
  Vec<ExternalAttr>, entry: Option<Span> }`: the attributes are a copy, the Rust struct borrows
  them), `is_entry_adapter`, `is_http_serve`, `is_http_service`, `is_exit_code(program, table, ty)`.
- Layers and `with`: `ArgsSource`, `LayerHoverItem`, `LayerInfo`, `LayerMemberOpened`,
  `MemberProvider`, `Supplier`, `WithBind`, `WithInfo` (Rust `Default` is `T.default()`),
  `layer_member_as_written(program, layer, member_idx: u64) -> str`,
  `member_as_written(program, item: WithItem) -> str`.
- Declarations: `TyTable` (`new(program)`, `con(def)`, `def(id)`, `self_ty(def)`, `lower(program,
  params, ty, mut diags)`, `handler_params(handler) -> Vec<TyParam>`, `decl_caps(def)`,
  `bound_effect(def)`, `error_tags()`, field `cons`), `is_immediate_effect(program, effect)`,
  `Signature { scheme, labels }`, `Signatures` (`collect`, `collect_with_builtins`, `get(def) ->
  Option<view Signature>`, `insert`, `init_params`, `layer_params`, `handler_effects`,
  `label_base`, `base_of`, `default_labels`), `InitParams`, `ImplHead`, `Traits` (`satisfies(...)
  -> Result<(), Unsatisfied>`, `impl_of`, `impls_of`, `head`, `supertraits`, `implies`, ...),
  `Unsatisfied`, `derivable(program, trait_def) -> Option<str>`, `head_def(program, ty_table, ty)`,
  `is_capability_type(ty)`.
- Diagnostics: `Diagnostic { span, kind }`, `DiagnosticKind` (every Rust variant with its field
  names; `is_warning()`), `BoundItem`, `EffectContext` (`provided_hosts()`), `HandlerArgsReason`,
  `ImmediateSource`, `InnerHandlerMismatch`, `LabelBaseReason`, `LayerArg`, `LeakFrom`,
  `MatchOnLogical`, `SuspendingCall`. Each has `debug() -> str`, the Rust derived `Debug`
  (`debug.blood`), which the tests print.
- Exhaustiveness: `Arm`, `CtorTable<T>` (the Rust associated type `Ty` is the type parameter `T`),
  `Lit`, `MatchCheck`, `Pat`, `TyShape<T>`, `VariantShape<T>`, `WITNESS_LIMIT`, `Witness` (`Show`
  is the Rust `Display`), `check_match(table, ty, arms: [Arm]) -> MatchCheck`.
- Inference: `InferCtx` (`new`, `new_var`, `new_row_var`, `unify`, `unify_exact`, `unify_contra`,
  `coerce`, `join` returning `Result` as in Rust, `expect`, `resolve`, `resolve_row`,
  `generalize`, `generalize_with`, `instantiate`, `instantiate_with_args`, `free_vars`, `errors()`
  as a slice, `take_errors`), `TypeError`, `TypeErrorKind` (the Rust `Box` is gone).
- Types: `CapElem`, `CapId`, `FnTy`, `ParamKind`, `Prim`, `Row` (`elems()` is a slice; `tags()`,
  `caps()`, `vars()`, `effect_tags()` return copies), `RowElem`, `RowVar`, `Scheme`, `SetKind`,
  `Tag`, `Ty`, `TyConData`, `TyConId`, `TyConKind`, `TyCons` (`data(id)` is the Rust `cons[id]`,
  `extend_params(id, ps)` the Rust `params_mut(id).extend(ps)`), `TyParam`, `TyVar`,
  `substitute_bound(ty, args: [Ty])`, and the constants `INT`, `INT64`, `UINT8`, `UINT`, `UINT64`,
  `FLOAT`, `BOOL`, `STRING`, `UNIT`.
- Display: the Rust `TyDisplay`, `RowDisplay` and `SchemeDisplay` values are the strings the
  functions return: `Ty.display(cons)`, `Ty.display_with(cons, bound)`, `Row.display(cons)`,
  `Row.display_with`, `Row.display_effects`, `Row.display_uses(cons, bound)`, `Scheme.display(cons)`.

## Differences from the Rust code

The observable output (types as displayed, diagnostics, their order, every table) is the Rust
crate's. The shape follows Blood:

- `BodyInfer` keeps its references as `view` fields; `BodyInfer.finish` takes `mut s` (a `move`
  of a struct holding views was refused, `friction/types.md`). `Scope` owns its parts, and the
  inference context it borrows in Rust (`Omitted::Fresh(&mut ctx)`) is moved into it and taken
  back with `Scope.finish(..).into_ctx()`.
- Recursive free functions over types iterate `Ty.children()` and rebuild with
  `Ty.with_children(kids)`, since a closure that calls its enclosing free function is refused.
- Maps: a Rust `FxHashMap`/`FxHashSet` whose iteration order reaches the output is
  `fxmap.FxMap`/`FxSet` (same order as Rust on aarch64: the solution of set variables, the set
  variables of task items); maps that are only looked up are `std.Map`/`std.Set`; `SparseMap`
  (a `BTreeMap` in Rust) is a `std.BTreeMap` index over a `Vec`, with `update(id) { mut v => .. }`
  for `get_mut`.
- `i128` integer literals use `emela.resolve.hir.I128`.

## Tests

```sh
blood test emela/types
```

The 373 Rust tests are ported under their Rust names (`lib_tests.blood` is `src/tests.rs`,
`exhaustiveness_tests.blood`, `sparse_tests.blood`, and `tests/**/*_tests.blood` for
`crates/emela-types/tests/`), the snapshot tests read the crate's `.snap` files in place, and
`tests/main_tests.blood` checks that every Rust test file has its Blood counterpart. The other
`*_tests.blood` files are tests of the port's own (`debug_tests.blood`, decl, body and check
helpers).

`oracle/compare.py` compares the type checker's diagnostics with the oracle `emela check` over
every `.emel` file of the repository and every project, as multisets of (code, path:line:col,
message, help), with the driver's wording ported in `oracle/render.blood` and its choice of entry,
`main` and test functions in `oracle/options.blood` (copies of driver code, for the comparison
only):

```sh
python3 emela/types/oracle/compare.py
```
