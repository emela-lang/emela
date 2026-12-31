# Language server `[lsp]`

This section defines the contents of the responses that `emela lsp` (`[cmd.lsp]`) returns over the Language Server Protocol (LSP). Positions and ranges are expressed by the rules of LSP (line and UTF-16 position).

## Supported requests and synchronization `[lsp.capabilities]`

- The server reads and writes JSON-RPC with `Content-Length` over standard input and output. On `exit` after `shutdown`, it ends with exit code 0.
- Text is synchronized in full (`TextDocumentSyncKind::FULL`). The server receives the open, change, save, and close notifications. It does not ask for the text in the save notification (`includeText: false`), but uses the text if it arrives.
- The server receives `workspace/didChangeWatchedFiles` (`[lsp.diagnostics]`). If the client declares `workspace.didChangeWatchedFiles.dynamicRegistration`, the server sends `client/registerCapability` after `initialized`, asking to watch `**/*.emel`, `**/Pome.toml`, and `**/Pome.lock` (and `**/*.emelx`, for the experimental feature `markup`) for creation, change, and deletion. Otherwise it registers nothing, and handles the notification if the client sends it anyway. The response to the registration does not change the server's behavior, whether it succeeds or fails.
- The server answers the following requests.
  - `textDocument/formatting` (`[lsp.formatting]`)
  - `textDocument/hover` (`[lsp.hover]`)
  - `textDocument/definition`, `textDocument/references`, `textDocument/documentHighlight`, `textDocument/typeDefinition`, `textDocument/implementation` (`[lsp.navigation]`)
  - `textDocument/documentSymbol`, `workspace/symbol` (`[lsp.symbol]`)
  - `textDocument/foldingRange`, `textDocument/selectionRange` (`[lsp.structure]`)
  - `textDocument/documentLink` (`[lsp.document-link]`)
  - `textDocument/completion`, `textDocument/signatureHelp` (`[lsp.completion]`)
  - `textDocument/rename`, `textDocument/prepareRename` (`[lsp.rename]`)
  - `textDocument/codeAction` (`[lsp.code-action]`)
  - `textDocument/inlayHint` (`[lsp.inlay-hint]`)
  - `textDocument/semanticTokens/full`, `textDocument/semanticTokens/range` (`[lsp.semantic-tokens]`)
- The completion trigger characters are `.`, `@` and `{`. The signature help trigger characters are `(` and `,`.
- The server does not answer `completionItem/resolve`. Completion items carry their full contents in the first response.
- Documents with URIs that are not `file:` (`untitled:` and so on) are not handled. Unsaved buffers get no diagnostics.
- The path of a URI is expressed with `%` encoding. All characters other than alphanumerics and `-._~/` are encoded.
- On Windows, the path of a URI for a file on a drive starts with `/` and the drive letter, and separates with `/`: the file `C:\a\b.emel` is `file:///C%3A/a/b.emel`. A received URI may write the drive letter in either case and the `:` with or without encoding. Files on a UNC path (`\\server\share\…`) are not handled.

## What is checked `[lsp.project]`

- The unsaved contents of an open document are used for checking instead of the contents on disk. Files that are not open are read from disk.
- The project a document belongs to is determined from its path by the rules of `[module.name]`. For a file inside a project, the input is the project directory, as with `emela check <project>` (the entry is `src/main.emel`). If no `Pome.toml` is found, the file is in single-file mode, and that file is the entry. Every open single file is checked as an entry.
- In single-file mode, only the files reachable from the entry through imports are read (`[module.name]`).
- If a folder in `workspaceFolders` of initialize (or `rootUri` if absent) has a `Pome.toml`, the server checks that project and reports diagnostics even before any file is opened. It does nothing for folders without `Pome.toml`.
- The check that produces diagnostics is the same as `emela lint` without `--fix` (`[cmd.lint]`): that of `emela check`, with lints. Because no target is chosen, target-dependent checks are not run (`[ext.decl]`).
- The language server applies the `[experimental]` of each Pome, as the commands do. It has no flags for experimental features.
- When answering a request, the server checks again with the contents at that point. When changes arrive in succession, the server reads all arrived notifications before checking, and if more changes have arrived after the check, it checks again without sending that result.

## Diagnostics `[lsp.diagnostics]`

- On every open, change, save, and close, the server re-checks the whole project the document belongs to and sends the results with `textDocument/publishDiagnostics`.
- When the client reports files changed on disk (`workspace/didChangeWatchedFiles`), the server checks again everything it checks (the workspace projects, and the projects and single files of the open documents) and sends the results. This covers files that are not open, and files that an open single file reads through imports. The following events are ignored.
  - Events for an open document: its unsaved contents are checked instead of the disk (`[lsp.project]`).
  - Creations and changes of files that are not `.emel`, `Pome.toml`, or `Pome.lock`. A deletion of any path is not ignored, because deleting a directory can arrive as one event for the directory.
- A file deleted from disk drops out of the check, so its diagnostics are cleared with an empty array by the rule below.
- The `code` of a diagnostic is the string of the diagnostic code (`E1007` and so on), and `source` is `emela`. Each note is appended to the end of the message as `\nnote: …`. Labels go into `relatedInformation`.
- `version` is set to the last received version for an open document, and is not set for files that are not open.
- A diagnostic without a determined position is attached at the start (0:0) of the following location.
  - Project resolution errors (E2006 pointing outside the source root and so on): the start of the opened document.
  - Diagnostics attached to a whole file, and diagnostics attached to a path not in the module table (a misspelled directory name and so on): the start of that path. Even if the path is a directory, it is sent with that URI.
  - Diagnostics not attached to any path (internal errors of the implementation and so on): the start of the entry. If there is no entry, the start of `Pome.toml`.
- Diagnostics for an open document are sent with the URI received from the editor. A file that is not open, if it is under a workspace folder, is sent with a URI formed by joining its path to the folder path received from the editor. Sending with a path that has symbolic links resolved makes the editor treat it as a different file.
- When two single files in the same directory are open and the same diagnostic appears twice, the duplicates are merged into one per file.
- On every check, all diagnostics are re-sent for every file that has diagnostics (even if unchanged from the previous time). An empty array is sent for files that were sent diagnostics last time and have none this time.
- Whether a file was sent diagnostics last time is compared by file path. When the way the URI of the same file is written changes (it was opened and became the editor's URI, or it was closed and went back to the server's URI), an empty array is sent to the old URI. The empty array is sent before the new diagnostics. This keeps the new diagnostics even if the editor treats the two spellings as the same file.

## Formatting `[lsp.formatting]`

- `textDocument/formatting` formats the whole document with the formatter (`[fmt]`). An open document is formatted from its unsaved contents, and a document that is not open from its contents on disk.
- The server returns a single `TextEdit` that replaces the whole document. If the document is already formatted, it returns an empty array.
- For a document that cannot be formatted (a syntax error, a failed formatter verification (`[fmt.io]`), an unreadable file, a URI that is not `file:`), it returns `null`. It does not respond with an error. Syntax errors are already reported as diagnostics (`[lsp.diagnostics]`).
- The formatting `options` (`tabSize`, `insertSpaces`) are ignored. Indentation and width are as in `[fmt.io]`.

## Hover `[lsp.hover]`

- For the name or expression under the cursor, the server shows the type and E (the error set) (`[type.inference]`). The display form of the type and E follows `[type.inference]`.
- The contents are Markdown, with the following written in an `emela` code block.
  - The name of a definition, and a name that refers to a definition: `name: type`. The type is the declared type, and for an inferred one, the generalized type.
  - A local variable (the bound position and references): `name: type`.
  - Any other expression: its type, and `fails E` on the next line if E is not empty.
  - For an expression, if R is not empty, a `uses { R }` line also follows the `fails E` line.
  - The name of a handler: the form `handler H[A](conn: Connection): E`. A handler without type parameters is written without brackets, and a handler without fields without parentheses. A handler for an effect with type arguments is shown with the type arguments substituted (`handler Fixed: State[Int]`). On the declaration the type parameters of the handler are shown as written (`handler Memory[S](value: S): State[S]`); on an item of a with, a layer, or the right of `by`, with the type arguments of that item substituted (`handler Memory[Int](value: Int): State[Int]`). If the E of init is not empty, an `init fails E` line is added, and if requires(H) or captures(H) (`[type.rules]`) is not empty, a `uses { R }` line with both is added; a captured capability is shown by the name of the parameter of init that gives it. Experimental (`dyn-handler`): a `dyn handler` is shown as `dyn handler H[A](params) -> E [fails Err]` (with `fails` shown when non-empty, whether written or inferred) and `uses { R }` on the next line if non-empty.
  - The name of a layer: `layer L(db_url: String) { H1, H2, Files.Open }` (in initialization order; without parentheses when the layer has no parameters, and with handler member items shown without arguments as `Files.Open` or `fs.Scratch`). If the union of the Es of the inits of the layer's items is not empty, an `init fails E` line is added. If the layer has requirements not satisfied inside it, or its items capture capabilities, a `uses { R }` line is added (listing capability parameters by name, as for functions and closures).
  - The name of a label (`[effect.label]`), and a name that refers to a label (`uses { AuditLog }`, `with AuditLog by H`): the declaration as is (`effect DebugLog of Console`).
  - A suspend fn (an effect operation and `@external suspend fn`): `suspend` is put before the type.
  - A pure fn (`[ext.decl]`): `pure` is put before the type, as `suspend` is.
  - The type of a capability value is shown as `use Logger` (`log: use Logger`). For an effect with type arguments, `use State[Int]`. Types are shown as written in source (`use Counter`, `Task[Int]`); the sets of capabilities they record are not written in them.
  - The type of a handler value shows the handler's name and its type arguments (`self: PostgresUsers`, `self: Memory[S]`).
- When the type of a value records capabilities (`[type.rules]`), the hover shows a line `capabilities: ...` below the type that names which capabilities the type of the value records: the variable of a named item, the handler of an item without a name (for an item that opens a handler member, also on the right of `by`, the handler member as written without its arguments: `Files.Open`, `fs.Open`), the parameter that received it, or `any` for a parameter of a quantified function type.
- The `uses { ... }` of a closure or a function lists capabilities by the same names (`uses { f, Console }`).

```
ns: List[use Counter]
capabilities: x, y
```
- Among the things containing the cursor position, the innermost (the one with the shortest range) is chosen. The end position of a range is not included.
- For a document that cannot be type checked, the server returns `null`.
- If the definition has a `##` documentation comment (`[lex.comment]`), it is shown as Markdown after the code block, separated by a horizontal rule (`[lsp.doc]`).
  - It is shown whether the definition is public or not.
  - For types and traits, and for methods that the type checker has not yet given a type, the code block shows the form of the declaration.
  - For a name implemented inside an impl or handler, the doc written on the implementation is shown, not the one on the declaration side.
  - The docs of an unnamed impl and of the init and release of a handler are shown only over their heads. They are not shown for expressions or bindings in the body.

## Navigation and references `[lsp.navigation]`

- `textDocument/definition` returns one location (`Location`) of the definition of the name. If there is no destination, it returns `null`. For a definition in the bundled core or std (`List.map`, `Std.Console.Console`), the location is in a copy of its source under `~/.emela/bundled/<version>/` (`[lsp.bundled-source]`).
- `textDocument/references` returns references inside the checked project (in single-file mode, the files reachable from the entry through imports). References inside the bundled core are not returned. If `includeDeclaration` is set, the name of the definition is also included. If there are no references, it returns `null`.
- `textDocument/documentHighlight` returns the occurrences of the same name in the same file. The name of the definition is included. Variables are immutable (`[fn.block]`), so the kind is always Text. If there is no name under the cursor, it returns an empty array.
- `textDocument/typeDefinition`, for a variable or expression, goes to the definition of the outermost named type of its type. It does not follow type arguments. For a capability value, it goes to the definition of its effect. For the name of a type or Trait itself, it goes to that definition. If there is no destination, as for built-in types, structural types and undetermined types, it returns `null`. A type in the bundled core or std goes to its copy (`[lsp.bundled-source]`). For expressions inside the body of a Trait impl, the destination is not derived from the type.
- `textDocument/implementation` returns, for the name of a Trait, the whole of each explicitly written impl, and for a method of a Trait, the names of the corresponding methods in the impls. For an impl that omits a default method, it points to the whole impl block. derive and built-in implementations are not returned. If there is nothing applicable, it returns an empty array.
- documentHighlight, typeDefinition, and implementation answer from the remaining results of name resolution and type checking even if the document has errors.
- The positions searched for a name include the end position of the range (the cursor right after the name). Things whose range contains the position are chosen first.
- Go to definition and find references answer per lexical token of a resolved name. A path like `Http.Client.get` is a separate reference at each segment.
- In an import path, each segment points to the module with the name up to that segment, if it exists (the `Util` of `import Util.Log` points to nothing if that module does not exist). The names in `{x, Y}` point to all of the imported definitions (for a type, the type and the constructor).
- The name of a handler operation and the name of a function in an impl point to the operation of the implemented effect and the function of the Trait.
- A method call is a reference of the function it calls. Go to definition, references and rename treat `x.f(...)` as `M.f(x, ...)`.
- Experimental (`markup`). The opening and the closing tag of an element are references of the fn, and the name of an attribute is one of the parameter. The names that markup implies (`text`, `fragment`, `children`) are not references.
- The location of a module's definition is the start of its file (an empty range).
- When finding references, definitions with the same name position (a type and its constructor, an error and its constructor) are treated as the same. The results are returned in order of file and position. References to a module do not include the location of the definition.

## Sources of the bundled core and std `[lsp.bundled-source]`

- The copies of the sources of the bundled core and std are under `~/.emela/bundled/<version>/`, where `<version>` is the string that `emela --version` prints. Inside it, the paths follow the paths of the modules (`core/...`, `std/console.emel`).
- The first time after it starts that a request would return a location in the copies, the server compares the directory with the bundled core and std. If the directory is missing or differs, the server writes the whole of core and std to a temporary directory and renames it into place, replacing the old one. A partly written directory is never seen.
- The files are read-only (0444) and the directories too (0555).
- If the directory cannot be written, the request returns `null`. The server writes the reason to its standard error once while it runs, and tries again on the next request that needs the copies.
- A document opened under the directory of the version of the running server is the bundled module its path names. The server does not read its contents, does not check it as a single file, and publishes no diagnostics for it. definition, typeDefinition and hover in it answer from the bundled module. `didChange` for it is ignored. A document under the directory of another version gets no checks and no answers.
- The copies are not included in references or symbols. Changes to them do not change the bundled core and std.
- Only the language server writes the directory; other commands do not read or write it. Directories of older versions are not removed. `~/.emela/bundled/` can be removed as a whole, and the server writes it again on the next jump.
- When `EMELA_LIB_DIR` is set (`[cmd.lib-dir]`), the server reads core and std from that directory when it starts, and the locations in core and std are the files in that directory. `~/.emela/bundled/` is neither read nor written. A document opened at the path of a bundled module in that directory is that module, under the same rules as a copy: the server does not check it as a single file, publishes no diagnostics for it, and ignores `didChange` for it. Changes to the files take effect when the server starts again.

## Symbols `[lsp.symbol]`

- `textDocument/documentSymbol` returns the declarations in the file as nested `DocumentSymbol`s. It does not check, and builds the result only from the syntax, so it answers even if there are type or import errors. It uses the unsaved contents if the document is open, and the contents on disk otherwise. For an unreadable file, it returns `null`.
- The kinds of symbols are as follows.

| Declaration | Kind |
|---|---|
| fn, local fn | Function |
| type, error | Struct |
| enum | Enum |
| variant | EnumMember |
| const | Constant |
| effect, trait | Interface |
| effect operation, fn of trait, impl, and handler | Method |
| handler, handler member, inner handler | Class |
| layer, impl | Namespace |
| field | Field |

- The children in documentSymbol are the variants of an enum, the fields of a type, error, variant, and handler, the operations and handler members of an effect, the fns of a trait, impl, and handler, the inner handlers of a handler, and the local fns (`[fn.local]`) in the body of a fn, a method or another local fn. Unnamed declarations are skipped. An impl is named `impl User: Show`, and its selection range is the name of the Trait.
- `workspace/symbol` returns the declarations of the projects in `workspaceFolders` (or `rootUri` if absent) and of the projects of open documents. It is the flattened form of the nesting of documentSymbol, without the local fns.
  - Modules that are not open are included. Dependency Pomes and the bundled core and std are not included. In single-file mode, only what is reachable from the entry through imports is included.
  - `query` filters by case-insensitive substring match on the name. If it is empty, everything is returned.
  - Only one symbol is returned per position. `containerName` is the name of the parent declaration or the name of the module.

## Folding and selection ranges `[lsp.structure]`

- `textDocument/foldingRange` and `textDocument/selectionRange` are built from the syntax tree of the unsaved contents without checking. They answer even if there are syntax, import, or type errors. For an unreadable document, they return `null`.
- foldingRange returns the following. Ranges of only one line are not returned. The end of a range is right after the closing bracket.
  - Kind region: multiline blocks, arms of match and escape, variants of an enum, fields of a type, error, and handler, and the bodies of trait, impl, effect, handler, and layer.
  - Kind imports: runs of imports on adjacent lines.
  - Kind comment: runs of comments on adjacent lines. `#` and `##` are not distinguished.
  - Runs of imports and comments are split by a blank line or by code in between.
- selectionRange returns, for each requested position, a chain of ranges from the token up through the parent syntax elements to the whole file. The same range is not repeated. If the position is on a token boundary, the token on the right is chosen. However, if only one side is whitespace or a comment, the other side is chosen. For a request that includes a position outside the document, it returns `null`.

## Document links `[lsp.document-link]`

- `textDocument/documentLink` returns a link for each file argument of `@external` (`[ext.decl]`) in the document: the second argument of `@external(target, "file", "name")` when its string starts with `./` or `../`. The link's target is the `file:` URI of that path taken from the directory of the document, written as for diagnostics (`[lsp.diagnostics]`): the URI received from the editor if the file is open, and otherwise the path joined to the workspace folder path received from the editor. `@export` and `@entry` take no file (`[ext.export]`, `[ext.entry]`), so they give no link.
- It is built from the syntax tree of the unsaved contents without checking, so it answers even if there are syntax, import, or type errors. For an unreadable document, it returns `null`.
- The range of a link is the contents of the string, without the quotes. In a multiline string, it is the one line that holds the path, without the indentation that the string removes (`[lex.literal]`).
- No link is returned for a path that does not name an existing file, for a string with an escape or an interpolation, or for a multiline string whose value has more than one line.
- Links are returned in source order. The server does not answer `documentLink/resolve`: the target is in the first response.

## Completion and signature help `[lsp.completion]`

- `textDocument/completion` returns all candidates for names that can be written at that position. Filtering by the partially typed name is left to the editor. The order of candidates is kept by putting sequential numbers in `sortText`.
- Experimental (`markup`). At the place of an attribute, the candidates are the parameters of the fn of the tag that are not written yet, except `children`.
- The kinds of candidates are as follows.

| Candidate | Kind |
|---|---|
| local variable | Variable |
| fn | Function |
| const | Constant |
| constructor | Constructor |
| type, error | Struct |
| enum | Enum |
| effect, trait | Interface |
| handler, layer | Class |
| effect operation, trait function | Method |
| field | Field |
| module | Module |
| reserved word, attribute name, target name | Keyword |
| label of a named argument | Property (`insertText` is `x: `) |

- The candidates returned depend on the context determined from the text before the cursor, as follows.
  - In a request whose `triggerCharacter` is `{`: nothing, unless that `{` opens the names of an `import`, an effect set (after `uses`, or written as a type argument), or an interpolation `#{ }` of a string. There, and in every other request, the contexts below apply.
  - Inside a comment (`#` or `##`, from the character after `#` to the end of the line) or inside the text of a string literal (`"` or `"""`): nothing. Inside an interpolation `#{ }` of a string, the contexts below apply as in code.
  - Right after `@`, with only a partially typed name: the attribute names `external`, `export`, `entry`, `test` and `deprecated` (`[kw.annotation]`). In the bundled sources, `intrinsic` follows them; elsewhere it is not shown, since writing it there is a compile error (E2201).
  - In the first argument of `@external(` and `@export(`, with only a partially typed name: the language names `js`, `wasm` and `c` (`[ext.decl]`, `[ext.export]`).
  - Before `{` on an `import` line: the next segment after the module name (`Log` for `import Util.`). Names of functions and types, and the module itself, are not shown.
  - Inside `import A.{`: the pub definitions of module A (including enum variants).
  - After `.`, when the left side is a sequence of capitalized names: the name to the left of `.` is looked up in the same order as `[module.resolution]` (imported modules, core modules, Traits). For a module, its pub definitions. For a Trait, its functions.
  - After `.`, otherwise: if the type of the left expression is a capability value, the operations of the effect. If its head is a named type, its fields (the description is the text of the written type), then the functions that can be called as methods (`[type.rules]`; kind Method, the first parameter left out of the signature). For other types, empty. Even for a `.` at the end of a line, the type of the left expression is computed and candidates are shown (`l.from.`, `c.now().`).
  - Right after `use`: effects only, including effects with type parameters (a capability type, `use State[`). Right after `uses`: effects only, without effects with type parameters, as inside its braces below; in the `uses E` of a type or an enum declaration (`[type.rules]`), effects with type parameters too. Right after `with`: handlers and layers, and the effects and labels that can be the X of an item `X by S` (`[effect.label]`), without effects with type parameters and without handlers that implement one, since an item without a name cannot provide them (E4109, `[effect.with]`). Such a handler is offered after `x = ` in an item, by the last rule of this list. Right after `by` in an item of a with: the handlers that implement the effect of X, that effect (when it has no type parameters) and its labels other than X, and the variables in scope whose type is a capability of that effect.
  - At the start of an item inside the braces of `uses` (`uses { `, `uses { Db, `), at the start of an effect set written as a type argument (`Tasks[E, { `), and after `handler H:`, `handler H(…):`, `handler H[…]:` or `handler H[…](…):`: effects only. Experimental (`dyn-handler`): the same holds after `->` of a `dyn handler` declaration or `dyn handler` member declaration, and after `:` of a static `handler` member declaration; inside a `dyn handler` body, `provide` is included among keyword candidates, and after `.` on a capability, a label or an effect without type parameters in `with`, `layer`, or `by`, static `handler` members and `dyn handler` members are offered (a handler member is not opened through the name of an effect with type parameters, E4306, and not through a label in a layer, `[effect.layer]`). Inside the braces of `uses` and in an effect set written as a type argument, effects with type parameters are not offered, since their names are not elements of any R (`[effect.decl]`). After `with H[` and `by H[`, the candidates of a type are shown.
  - After `fails` written after a type, and after `|` in its error set (`fails NotFound | `, also on a continuation line): errors only.
  - After `impl T:`, after `trait T:` and `+` in its supertraits, after `:` and `+` of a type parameter in the type parameters of a declaration (`fn f[A: `), and after `derive` and `,` in its list: traits only.
  - In a type: after `name:` in the parameters of a function and in the fields of a type, an error, a handler or a variant, after `name:` at the start of a statement (the type of a binding), after `const C:`, after `->` that follows the parameters of a function or of a function type, at the start of a parameter of a function type (`fn(`), at the start of a positional field of a variant, and at the start of a type argument or after `|` in it (`List[`, `Map[K, `): types, enums and errors, followed by the imported and core modules that have a pub type, enum or error. Locals and reserved words are not shown.
  - A `name:` inside the parentheses of a call is a label, and what follows it is a value. `->` after a pattern (a match arm) is followed by a value. In the parameters of a lambda and of `init`, and after a pattern other than a name, the type position is not told apart from an expression, and the candidates of the next item are shown.
  - Otherwise: in this order, the visible local variables (innermost first), the definitions of this module (including variants), the names listed in imports, the imported modules, the core modules whose name has one segment (except `Prelude`), the definitions of Prelude, and reserved words (except `as`). For the same name, only the first one is shown.
- The type of an operation candidate of a capability value is the type with the effect's type parameters replaced by the type arguments of the capability value.
- At the start of an argument in a call (after `f(` or after a comma, when only a partially typed name is there), the labels of the callee not yet written are shown first (the name is `x:`, and the description is the argument's type), followed by value candidates. They are not shown after a label (the value position of `x: `).
- `textDocument/signatureHelp` returns exactly one signature: the type of the call and the labels of its arguments (there is no overloading). The range of an argument is expressed as UTF-16 positions inside the label of `ParameterInformation`. If the argument position of the cursor exceeds the number of arguments, `activeParameter` is not set.
- Signature help has the form `name(label: type, …) -> return fails E uses { R }`, and is shown for the innermost call whose parentheses contain the cursor. For an unclosed call, the end position of the range is also treated as inside the parentheses. The argument at the cursor is the argument with that label if the partially typed argument starts with `label:`, and otherwise is determined by the number of commas outside nested brackets (commas inside strings are not counted). If the label of the partially typed argument is not among the remaining arguments, no argument is marked as active.
- Experimental (`default-arguments`). Signature help shows the default value of a parameter (`[fn.args]`) after its type, as it is written: `port: Int = 5432`. In a module that does not enable the feature it shows none, since a call there passes every parameter.
- For a call on the right side of a pipe (`x |> f(a)`), both signature help and label completion exclude the first argument, which the left side fills (`[fn.pipe]`).
- For a call on the right side of a pipe where the first argument is written by name (`xs |> List.fold(xs: ys)`), no argument is marked as active. When the right side is not a call (`x |> log.info`), no signature help is shown.
- The `documentation` of completion and signature help shows the doc of the definition (`[lsp.doc]`) as Markdown `MarkupContent`. The doc of a function is not split per argument. Completion of a named argument of a constructor shows the doc of the corresponding field.

## Rename `[lsp.rename]`

- `textDocument/rename` returns a `WorkspaceEdit` that renames the name across the whole project, using `changes` (edits per URI). Edits to files that are not open are included.
- A name that cannot be renamed, and a new name whose lexical class (`[lex.name]`) does not match, are answered with a `RequestFailed` error response. The messages have the forms `this name cannot be renamed` and `` `figure` is not a valid type name ``, and the editor displays them.
- `textDocument/prepareRename` returns `null` for a name that cannot be renamed.
- The names that cannot be renamed are modules, `self`, definitions in the bundled core and definitions without source, and impl. The new name MUST be a single lexical token of the same lexical class (`[lex.name]`) as the original name. Conflicts with names in the same scope are not checked.
- A type and its constructor, an effect operation and its handler implementations, and the `{x}` of an import are renamed together.
- The shorthand of a named argument (`NotFound(id:)`) and of a field pattern (`User(name:)`) is replaced with `id: new_name`, keeping the label.

## Code actions `[lsp.code-action]`

- There are three kinds: `refactor.rewrite`, `quickfix` and `source.fixAll.emela`. If `context.only` is given, the kinds are narrowed. The edit is a `WorkspaceEdit.changes`, and edits only the target file.
- `refactor.rewrite`: inserts the inferred result into the omitted annotations of a top-level fn (`[module.pub-signature]`). It is not tied to a diagnostic. It is left out when the response has the quick fix of W3003 for the same fn.
  - It is offered for a top-level fn with a body when the range covers the fn's header (from `fn` to just before the `{` of the body). It is also offered for fns that are not pub.
  - If the return type is omitted, `-> T` is added, together with `fails E` if the inferred E is not empty. Nothing is added to a fn that writes the return type and omits fails (because E is fixed to the written fails clause, `[error.fails]`).
  - If the `uses` clause is omitted, `uses { R }` is added if the inferred R is not empty. It goes after the fails clause or the return type.
  - Hidden sets of the parameters are excluded from E and R: those of function types (`E(f)`), and those of capability types and capability-bound types (`c: use Logger`, `t: Task[A]`, `[type.rules]`). When a hidden set appears in the return type, the return type and fails are not added.
  - A clause is not added when it contains a definition that cannot be written unqualified in this file (types and errors of other modules not listed in an import), a capability, a capability type (`use E`), an undetermined or broken type, or a tuple with one element.
  - The title has the form ``Add inferred `-> Int fails NotFound` ``.
- `quickfix` fixes a diagnostic, and lists the target diagnostic in `diagnostics`.
  - The target diagnostic is chosen from the result of checking at the time of the request, by diagnostic code, file, and range of the primary location. It does not depend on `context.diagnostics`. Diagnostics without a code are not handled.
  - If the requested range is empty, the diagnostics that contain the cursor (excluding the end of the range) are chosen. If it is not empty, the diagnostics whose ranges overlap are chosen.
- Each quick fix is automatic or manual. `emela lint --fix` (`[cmd.lint]`) and `source.fixAll.emela` apply the automatic ones.
  - A quick fix is automatic when there is one way to fix the diagnostic, the edit keeps the meaning of the program (for a form that is no longer written, the meaning it had), and the edit does not hide a sign of a mistake.
  - The quick fixes of W3003, E1402, E1403, E1404, E1405, E1406, E2115, E4014, E4108, E4410 (effect alias fixes only), W5001 and E5002 are automatic. The others are manual.
- `source.fixAll.emela` applies the automatic quick fixes of the whole document in one edit, whatever the requested range is. It is offered only when `context.only` asks for it (`source`, `source.fixAll` or `source.fixAll.emela`) and there is such a fix. When the ranges of two fixes overlap, one is left out by the rule of `[cmd.lint]`. The fixes are not repeated. The title is ``Apply all automatic fixes``. The server does not apply it by itself when a document is saved.
- The fixes are as follows.
  - W3003 (a `pub fn` omits annotations): inserts the inferred annotations, with the edit and the title of `refactor.rewrite` above. It is not offered when no clause can be written. Experimental (`dyn-handler`): for a top-level `pub dyn handler` with a body that omits `fails` when its inferred E is non-empty (`[module.pub-signature]`), inserts `fails ...` after `-> E` (automatic quick fix).
  - E3102 (match is not exhaustive): adds the examples of missing patterns reported by the exhaustiveness check (`[fn.match]`) at the end of the arms. The body of each arm is the Prelude `todo()`. Constructors are qualified with an already imported module if needed. When a name cannot be written in a single way, `_ -> todo()` is added. When the number of examples reaches the limit, the same `_ -> todo()` is added at the end.
  - E3301 (an impl is missing methods): adds the missing methods together at the end of the impl body, in declaration order. Only the argument names are taken from the trait, and types, fails, and uses are not written. The body is `todo()`. It is offered only when the cursor is inside the head of the impl (`impl User: Show`), not at `{` or inside the body.
  - Imports for E2101 (undefined name): candidates are chosen from the module table and the checked public definitions. For a qualified name like `Report.print`, `import Report` is added. For an effect that is not imported, and the like, an import of the form `import Std.Console.{Console}` is added. Each candidate is a separate action. No edit is offered that makes an effect operation callable in the form `Effect.op` (`[module.resolution]`, `[effect.use]`).
  - Misspellings for E2101 and E2102: from the completion candidates at that position, excluding reserved words, labels, and names of a different uppercase/lowercase lexical class, the name is replaced with the closest name within the same edit distance as name resolution (within one third of the name length, at least 1). On a tie, the name from the inner scope is chosen.
  - E3201 and E4301 (the E and R of the body are not included in the declaration): writes the union of the body's E and R and the written clauses, by the same rules as inserting omitted annotations. Written elements are not removed. For E4301 on main, test, const, and handler operations, no edit that propagates uses is offered.
  - E1402 and E1403 (the old form of impl and handler heads): for E1402, the head (from `impl` to the end of the head) is replaced with the rewritten head. For E1403, the text from after the name (or after the field sequence, if any) up to `implements` is replaced with `:`. The rewritten form is the same as the form shown in the diagnostic message (`[diag.list]`).
  - E1404 (the old clause): replaces the clause with its canonical form (`use Db` becomes `uses { Db }`).
  - E1405 (`fn(...)` written as an expression): replaces the function with an anonymous function, as the formatter does (`[fmt.closure]`).
  - E1406 (a guard written after `if`): replaces `if` with `where`.
  - E2115 (an old name of the bundled std): replaces the name when it was renamed. The title has the form ``Write `Tasks` ``.
  - W5001, and E5002 for `uses {}` on an external function that is neither a pure fn nor a `suspend fn` (`[ext.decl]`): removes `uses {}` and writes `pure` before `fn`, as the formatter does (`[fmt.signature]`). The title is ``Write `pure fn` ``. It is not offered when the clause has a comment inside, which the formatter does not rewrite either.
  - W3002 (a type parameter that does not appear in the type of the fn): removes the type parameter together with its bound and the `,` that separates it from its neighbour. When the list becomes empty, the brackets are removed too (`fn f[A]() -> Int` becomes `fn f() -> Int`). It is not offered when the type parameter appears in a type annotation inside the body, because removing it makes that annotation E2101. The title has the form ``Remove type parameter `A` ``.
  - E4014 (the name of a handler written for its value, `[effect.handler]`): replaces the name with `Self`. For a record update, it also replaces `..x` with the fields that are not written, each read from x (`m: a.m`); for a record update whose expression after `..` is not a name, no fix is offered, since the rewrite would evaluate it more than once. The title has the form ``Write `Self` in place of `PostgresUsers` ``.
  - E4001 (a handler is missing operations): adds the missing operations together at the end of the handler body, in the order of the diagnostic. Each takes the parameter names of the operation's declaration, and its body is `todo()` (`fn sleep(ms) { todo() }`). Missing handler members are not added; when only handler members are missing, no fix is offered. The title is ``Implement missing operations``.
  - E4006 (a handler with fields has no init): adds `init { Self(f: todo(), ...) }`, with every field in declaration order, at the start of the handler body. It is not offered for an inner handler, whose init takes the parameters of its handler member. The title is ``Add `init` ``.
  - E4017 (an implementation written `suspend fn`): writes `fn`, removes the parameter `resume` if there is one, and replaces the call `resume(x)` with `x`. When the implementation takes `resume`, it is offered only when the only use of `resume` is a direct call at the end of the body. The title has the form ``Write `fn sleep`, which returns its result``.
  - E4410 (`use E` written as an expression, `[effect.use]`): applies the rewrite that the help names, when it is an effect alias and `use E` is not an argument of a call (`x = use E` becomes `x <- E`, and for `(use E).op(...)` and `use E.op(...)` an effect alias is inserted before the statement and the operation is called on it; if its name is taken in the function, a number is added to it). Where its last help names `with x = E` for `x = use E` whose x is a single name without a type annotation, offers a manual quick fix that encloses the statements after it up to the end of its block in `with x = E { ... }`, and removes `x = use E`. That fix is not offered when no statement follows. Its title has the form ``Bind `log` with `with log = Logger` ``. No fix is offered for an effect with type parameters, which is not used by name (E4306, `[effect.decl]`).
  - E4108 (an item that opens without parentheses, `[effect.with]`): adds `()` after the name, and after its type arguments if there are any. The title has the form ``Write `FakeKv()` ``.
  - E3105 (a constructor pattern omits named fields): offers two fixes. One adds `..` after the fields written (``Ignore the remaining fields with `..` ``). The other adds the missing fields after the fields written, in declaration order, each as a field that binds its name (`User(id:)` becomes `User(id:, name:)`; ``Add missing fields `name:` ``).
  - W3101 (an unreachable arm): removes the arm, in a match or an escape. When nothing else is on its lines, the lines are removed with it. The title is ``Remove unreachable arm``.
  - W3301 (a derived implementation that is never required): removes the trait from `derive`, together with the `,` that separates it from its neighbour. When it is the only trait, the whole `derive` clause is removed. The title has the form ``Remove `Show` from `derive` ``.
- There is no diagnostic for unused imports, so there is no quickfix that removes them.

## Inlay hints `[lsp.inlay-hint]`

- `textDocument/inlayHint` shows, inline, the types and the E and R (`[type.inference]`) that are not written in the source.
- The kind is `Type` for types and omitted annotations, and `Parameter` for the E and R of calls.
- A type (`: Int`) is shown right after the name. Others are shown with a space on the left.
- The following are shown.
  - Omitted annotations of a top-level fn and of a local fn: if the return type is omitted, `-> T fails E uses { R }` (E and R only if not empty, and R only if the uses clause is omitted too). If only the uses clause is omitted, `uses { R }`. Hidden sets (`E(f)`) are shown as is. Whether they can be written is not considered.
  - The type `: T` of bindings without type annotations (whose pattern is a single variable), of arguments of anonymous functions, and of arguments of handler operations and impl functions. Capability values, and types containing undetermined or broken types, are not shown.
  - The type arguments of a handler with type parameters at an item of a with, a layer, or the right of `by`, when they are not written (`[Int]` right after `State` in `count = State(0)`). The kind is `Type`. They are not shown when they contain undetermined or broken types. Type arguments generalized into the enclosing declaration (`[effect.with]`) are shown in the display form of `[type.inference]`.
  - The E and R (`fails E uses { R }`) of calls and pipelines in statement position (a statement, the right side of a binding, the end of a block). Nothing is shown if both are empty. Nothing is shown for nested calls.
- If the end of the requested range is outside the file, it is treated as the end of the file.

## semantic tokens `[lsp.semantic-tokens]`

- Only capability values (the x of `with x = H`, a parameter of type `use E`, `[effect.use]`) are marked. Both the bound name and the names that refer to it (including inside closures) are marked. Other tokens such as functions and types are not returned. This avoids overlapping with the editor's regex-based highlighting.
- In addition to local variables that became capability values in type checking, a binding whose right side is `use X` (whose pattern is a single variable), which is an error (E4410), is treated as a capability value even if `X` cannot be resolved. Even with syntax or type errors, the server returns as much as it can determine.
- The legend has one token type, `variable`, and one modifier, the custom `capability`.
- The server answers `full` and `range`, and does not answer `full/delta`. `resultId` is not set.
- If the end of the requested range is outside the file, it is treated as the end of the file. For a document that cannot be checked, the server returns `null`.

## Showing documentation comments `[lsp.doc]`

- The doc shown in hover, completion, and signature help is taken from the `##` comments of the sources used for checking (including unsaved contents, dependency Pomes, and the bundled core and std). Unlike `emela doc`, which shows only `pub` definitions, the language server shows docs whether the definition is public or not.
- From each line of a doc, only `##` and the one space right after it are removed. Line breaks and deeper indentation are kept.
- A doc that is empty or only whitespace is not attached. Candidates without a doc, local variables, and reserved words are not shown the doc of another definition.
