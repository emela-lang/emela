# Revision history `[history]`

This is the record of changes to the specification. New entries are added at the top. Each entry names the sections it changed. A number without a repository (`#1034`) is a pull request of emela-lang/emela, where the specification was kept until 2026-12; later entries name the pull request of emela-lang/spec.

## 2026-12-31 (Postfix ? and ! become stable)

- `[diag.list]`, `[grammar.expr]`, `[intro.experimental]`, `[kw.non-keyword]`, `[fn.operator]`, `[fn.loop]`, `[error.fail]`, `[error.escape]`, `[error.fails]`, `[error.not]`, `[type.rules]`, `[trait.builtin]`, `[dyn.order]`, `[lib.prelude]`, `[lib.api-rules]`, `[api.prelude]`, `[api.option]`, `[api.result]`, `[fmt.space]`: The experimental feature `option-error-operators` becomes stable in 0.30.0. Postfix `!`, `?` and `?T?`, the type `Result` with the constructors `Ok` and `Err` in the Prelude, and `Option.Missing` no longer depend on `[experimental]`, and W3203 is reported in every module. A module that defines or imports `Result`, `Ok` or `Err` keeps its meaning, and receives W2102. The name `option-error-operators` is accepted with W2304 (`[intro.experimental]`). The proposals are `option-error-operators` (emela-lang/emela#1034) and `remove-bool-divert` (emela-lang/spec#27); this change is emela-lang/spec#193.

## 2026-12-31 (scoped with becomes stable)

- `[diag.list]`, `[grammar.expr]`, `[intro.experimental]`, `[kw.contextual]`, `[fn.block]`, `[fn.loop]`, `[effect.with]`, `[fmt.block]`: The experimental feature `scoped-with` becomes stable in 0.30.0. The statement `scoped with` no longer depends on `[experimental]`. The name `scoped-with` is accepted with W2304 (`[intro.experimental]`). The proposal is `scoped-with` (emela-lang/spec#107); this change is emela-lang/spec#190.

## 2026-12-31 (Dynamic handlers become stable)

- `[diag.list]`, `[grammar.decl]`, `[grammar.expr]`, `[intro.experimental]`, `[kw.reserved]`, `[kw.contextual]`, `[kw.annotation]`, `[module.pub-signature]`, `[module.resolution]`, `[data.type]`, `[fn.decl]`, `[fn.block]`, `[error.fails]`, `[effect.decl]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.dyn-handler]`, `[effect.layer]`, `[effect.escape]`, `[effect.state]`, `[effect.label]`, `[effect.host]`, `[effect.external]`, `[type.fn]`, `[type.rules]`, `[type.effect-bound]`, `[trait.decl]`, `[task.group]`, `[task.background]`, `[task.semaphore]`, `[task.queue]`, `[dyn.with]`, `[api.std.state]`, `[api.std.task]`, `[api.std.semaphore]`, `[api.std.queue]`, `[api.std.generator]`, `[open.next]`, `[fmt.block]`, `[fmt.decl]`, `[lsp.hover]`, `[lsp.completion]`, `[lsp.code-action]`: The experimental feature `dyn-handler` becomes stable in 0.30.0, as decided on 2026-12-30. The proposal says that it is released first as an experimental feature; it becomes stable without such a release, since 0.30.0 is the first release that has it. `dyn handler`, `provide { ... }` and static `handler` members no longer depend on `[experimental]`, and `provide` is a reserved word in every module. The name `dyn-handler` is accepted with W2304 (`[intro.experimental]`). The built-in handlers, and the handler members of Semaphore, are declared as `dyn handler`s; the items that open them do not change. W4003 is reported in every module. A handler with fields, an init, a release or empty parentheses and a handler member declared with parentheses (W4004), and a handler member written as an expression in an init (W4005), are deprecated, and are removed in 0.31. The messages of E4011, E4106 and E4303 for `dyn handler`s and static `handler` members are written down. The proposal is `dyn-handler` (emela-lang/spec#111); this change is emela-lang/spec#190.

## 2026-12-31 (Two adjacent `?` are a syntax error)

- `[grammar.expr]`, `[fmt.space]`, `[diag.list]`: Two `?` with nothing between them (`e?Boom??Late?`, `e??`) become a syntax error, E1118. Whitespace or a parenthesis separates them (`e?Boom? ?Late?`), and `emela fmt` writes one space there. This is decided before `option-error-operators` becomes stable, so that `??` stays free for a later operator. Adopted in the proposal `adjacent-question-marks` (emela-lang/spec#192).

## 2026-12-31 (Completion after an opening brace)

- `[lsp.capabilities]`, `[lsp.completion]`: `{` becomes a completion trigger character of the language server, next to `.` and `@`. A request triggered by `{` returns candidates only where the brace opens the names of an import, an effect set or an interpolation, and nothing where it opens a block or a body. Adopted in the proposal `lsp-brace-trigger` (emela-lang/spec#191).

## 2026-12-31 (Effects with type parameters only through capabilities)

- `[effect.decl]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.dyn-handler]`, `[effect.layer]`, `[effect.escape]`, `[effect.state]`, `[effect.label]`, `[type.fn]`, `[type.rules]`, `[task.group]`, `[task.background]`, `[ext.decl]`, `[dyn.with]`, `[dyn.defect]`, `[grammar.decl]`, `[grammar.expr]`, `[lib.layers]`, `[lib.http-service]`, `[api.std.state]`, `[api.std.console]`, `[api.std.process]`, `[api.std.clock]`, `[api.std.http]`, `[api.std.command]`, `[api.std.file-system]`, `[api.std.platform]`, `[api.test-handlers]`, `[lsp.completion]`, `[lsp.inlay-hint]`, `[lsp.code-action]`, `[target.wasm.output]`, `[diag.list]`, `[open.list]`, `[open.next]`: - An effect with type parameters (State, and the built-in effects Tasks, Spawn, Queue, Generator and Yield of std, and an effect declared as `effect Repo[K, V]`) is used only through capabilities and labels. Its capability is made by a named item (`with count = State(0)`) and passed as a value (`c: use State[Int]`). A label fixes its type arguments and is used by name (`effect Hits of State[Int]`). - Its name is not an element of any R. Writing it in a uses clause, in the R of a function type or in an effect set written as a type argument, declaring an effect alias of it, binding it with a named item (`with s = State[Int]`, `with tasks = Tasks`), opening a handler member through its name, writing it on the right of `by`, and a result type in which a capability set would be its name are compile errors (E4306). An item without a name that would provide it by name — a handler, an item that opens a handler member, an item `X by S` whose X is such an effect (`State[Int] by c`, `Queue[Node] by q`), or an item of a layer — is a compile error (E4109). - The eight test handlers of std (TestConsole, TestClock, TestStdin, TestStdout, TestStderr, TestFileSystem, TestHttp and TestCommand) take the capabilities of their states as arguments of init (`TestConsole(out:, err:)`), and the app of `Http.serve` takes the capability of the background of its launch as its second parameter. ```emel # compile errors with this proposal (E4306) fn count() -> Int uses { State[Int] } { st <- State[Int] st.get() } # std test handlers take the capabilities of their states instead of requiring State by name @test fn greets() { with out = State([]), err = State([]) { with TestConsole(out:, err:) { greet(1) } assert out.get() == ["Hello, 1!"] assert err.get() == [] } } ``` Items without a name that provide an effect with type parameters (`with State(0)`, `with Tasks()`, `with State[Int] by c`) become E4109, while named items that open a handler (`with count = State(0)`) and labels (`effect Hits of State[Int]`, `with Hits by State(0)`) stay. This decides `[open.list]` #35, and spec#52 (two `Task.Background` items whose `Spawn`s differ in set type arguments) by making both of its items compile errors. It builds on `state-handler` (spec#54), which adds the named item `with count = State(0)`, and lands in the minor version that removes `State.run` or a later one, since the signature of `State.run` uses State by name. Adopted in the proposal `generic-effects-by-capability` (emela-lang/spec#57).

## 2026-12-31 (Default values belong to the Pome of the call)

- `[fn.args]`, `[lsp.completion]`, `[diag.list]`: A call can leave out a parameter that has a default value only in a module that enables the experimental feature `default-arguments`. In a module that does not, the call passes every parameter (E3101), also when the fn is in a Pome that enables the feature. The messages of E3201 and E4301 in a default value are decided too. Adopted in the proposal `default-arguments-across-pomes` (emela-lang/spec#186).

## 2026-12-31 (Default values of parameters)

- `[intro.experimental]`, `[grammar.decl]`, `[fn.args]`, `[ext.decl]`, `[ext.export]`, `[fmt.signature]`, `[cmd.pome]`, `[lsp.completion]`, `[diag.list]`: A parameter of a top-level fn can have a default value. A call that leaves the parameter out passes that value. It lands as the experimental feature `default-arguments`. ```emel fn connect(host: String, port: Int = 5432, tls: Bool = False) -> String { "#{host}:#{port}#{if tls { " tls" } else { "" }}" } connect("a") # a:5432 connect("b", 1) # b:1 connect("c", tls: True) # c:5432 tls ``` Adopted in the proposal `default-arguments` (emela-lang/spec#102).

## 2026-12-30 (A host type is not bound to a capability)

- `[kw.annotation]`, `[type.rules]`, `[ext.host-type]`, `[trait.builtin]`, `[grammar.decl]`, `[task.group]`, `[api.std.task]`, `[diag.list]`: An `@external type` can no longer have `uses E` (E5007). A capability-bound type is then never a boundary type, and its values cannot leave the with of the capability through an external function. `Task` of `Std.Task`, whose values the runtime represents, is declared with `@intrinsic` instead of `@external`. Adopted in the proposal `external-type-uses` (emela-lang/spec#184).

## 2026-12-30 (An error does not hold a capability)

- `[error.decl]`, `[effect.use]`, `[effect.escape]`, `[type.rules]`, `[diag.list]`: The type of a field of an error cannot hold a capability type or a capability-bound type. A capability then has no way out of its with in an error, and the check is at the declaration of the error. Adopted in the proposal `error-capabilities` (emela-lang/spec#151).

## 2026-12-30 (A type given to an external function is determined)

- `[ext.decl]`, `[diag.list]`: A type variable that is still undetermined after inference is not a boundary type, so giving one to a type parameter of an external function is a compile error (E5006) that asks for a type annotation. The help of E5006 also changes in two forms where it could not be followed: a type parameter made by generalization, and `Self` in a trait. Adopted in the proposal `undetermined-boundary-type` (emela-lang/spec#180).

## 2026-12-30 (A task of an HTTP service can use ProcessHost)

- `[lib.http-service]`, `[api.std.http]`: The tasks that the fn of an HTTP service starts with Spawn can have the host kind ProcessHost in their R, as the fn itself can. In the type of `Http.serve`, `Spawn[F, { Async }]` becomes `Spawn[F, { Async, ProcessHost }]`. Adopted in the proposal `http-task-process-host` (emela-lang/spec#178).

## 2026-12-30 (Std.Seq follows the API conventions, and takes only pure functions)

- `[api.std.seq]`: In `Std.Seq`, the function argument of `filter` and `find` is named `f`, the initial value of `scan` and `fold` is named `from`, and `find` and `fold` accept only pure functions, as `map`, `filter` and `scan` already do. `Std.Seq` is not in a release yet, so the change lands with it in 0.30. Adopted in the proposal `seq-conventions` (emela-lang/spec#177).

## 2026-12-30 (Unsigned integer types become stable)

- `[intro.experimental]`, `[data.basic]`, `[lib.prelude]`, `[ext.c-host]`, `[api.uint8]`, `[api.uint]`, `[api.uint64]`, `[api.std.dynamic]`, `[api.std.dynamic.number]`, `[api.std.shape]`: The experimental feature `unsigned-int` becomes stable in 0.30.0, as decided on 2026-12-13. The types UInt8, UInt and UInt64, their core modules, the functions of `Std.Dynamic` and `Std.Dynamic.Number` for them, and the variants of `Shape` for them no longer depend on `[experimental]`. The name `unsigned-int` is accepted with W2304 (`[intro.experimental]`). The proposal is `unsigned-int` (emela-lang/emela#1021); this change is emela-lang/spec#34.

## 2026-12-30 (A function does not cross the boundary of the host: remove callbacks)

- `[glossary.terms]`, `[grammar.decl]`, `[effect.host-access]`, `[effect.external]`, `[type.effect-bound]`, `[ext.decl]`, `[ext.boundary]`, `[ext.exception]`, `[ext.export]`, `[lib.layers]`, `[api.std.tcp]`, `[api.std.command]`, `[target.js.value]`, `[target.native.unsupported]`, `[target.native.export]`, `[target.wasm.external]`, `[fmt.signature]`, `[diag.list]`, `[open.list]`: A function type is no longer a boundary type. A function of the program is not given to the host (a callback), and a function of the host is not given to the program. The attribute `@borrowed` is removed with callbacks. That only boundary types cross the boundary is now checked for external functions, in their declarations and in the types given to their type parameters. `pure fn`, host kinds, and the constraints `Immediate` and `Pure` stay as they are. Adopted in the proposal `remove-callbacks` (emela-lang/spec#124).

## 2026-12-30 (scoped with, a with whose body is the rest of its block)

- `[intro.experimental]`, `[grammar.expr]`, `[kw.contextual]`, `[fn.block]`, `[fn.loop]`, `[effect.with]`, `[fmt.block]`, `[diag.list]`: A statement `scoped with items`, whose body is the rest of its block. It lands as the experimental feature `scoped-with`. ```emel fn main() { scoped with hits = State(0), ConsoleLogger log <- Logger hits.update(|n| n + 1) scoped with misses = State(hits.get() * 10) log.info("#{hits.get()} #{misses.get()}") } ``` means ```emel fn main() { with hits = State(0), ConsoleLogger { log <- Logger hits.update(|n| n + 1) with misses = State(hits.get() * 10) { log.info("#{hits.get()} #{misses.get()}") } } } ``` Adopted in the proposal `scoped-with` (emela-lang/spec#107).

## 2026-12-30 (Hosts with an event loop of their own on the native target)

- `[ext.c-host]`, `[target.native.event-loop]`: `emela.h` gets two functions. With them, a C host that has an event loop of its own, that of a window for example, can run it on the runtime's thread, while timers, file descriptors and fibers of the program go on. ```c bool em_run_ready(void); typedef struct em_wait { int fd; bool writes; } em_wait; size_t em_waits(em_wait *to, size_t cap, int64_t *ms); ``` No Emela source changes. Adopted in the proposal `host-event-loop` (emela-lang/spec#98).

## 2026-12-30 (Dynamic handlers (`dyn handler` and `provide`))

- : - Split effect providers into two symmetric forms, available both at the top level and as members of an `effect`: - **Static `handler`**: has no parameters, fields, `init`, or `release`, and is opened without parentheses in `with`, `layer`, and on the right of `by`. - **Dynamic `dyn handler`**: takes parameters (even when empty), runs setup code, may have a `release`, and is opened with parentheses (`dyn handler H(params) -> E [fails ...]`). - Every *provide position* of a `dyn handler` body ends with `provide { ... }` (containing the operations, member implementations, and an optional `release { ... }` block) or an expression of type `Never`. The body of the `with` runs at the `provide`, followed by the `release` block and then the releases of the inner `with` expressions that enclose the `provide`. `release` keeps empty `E` (E4007); receiving an `Outcome` and allowing `release` to fail are left to separate proposals. - Operations, nested members, and `release` inside `provide { ... }` lexically capture the parameters, local bindings, and capabilities from enclosing `with` expressions. They are closures: everything they depend on is bound when the handler is opened, and they cannot use an effect by name (E4301). A dependency of a provider is bound before `provide` (`with log = Logger { provide { ... } }`) and captured; the host effects need no binding, because their only provider is the host. So `requires(H)` is what the setup and `release` need, together with the host effects, and is satisfied at the `with`. - Existing `handler` declarations keep their behavior: an effect used by name in an operation or in an inner handler still reaches the provider at the opening `with`. Such uses get a warning (W4003), and become an error only when the deprecated forms of `handler` are removed. - Introduced as the experimental feature `dyn-handler` (`[intro.experimental]`). Once stable, handler fields, `init`, `release` on `handler`, `Self(...)`, parenthesis-form `handler` members, and handler member expressions inside `init` are deprecated and then removed, replacing `init-provide` (emela-lang/spec#36) and `handler-implicit-init` (emela-lang/spec#38). Adopted in the proposal `dyn-handler` (emela-lang/spec#111).

## 2026-12-30 (A Pure set type parameter receives an element last)

- `[type.rules]`, `[open.list]`: When an element can go into one of several set type parameters, those that have to be `Pure` are now taken after those that have to be `Immediate`, whatever the order of declaration. An effect that is Immediate no longer goes into a `Pure` parameter when an `Immediate` one can take it. Adopted in the proposal `pure-parameter-last` (emela-lang/spec#141).

## 2026-12-30 (Which set type parameter receives an element)

- `[type.rules]`, `[open.list]`: When a set with two or more set type parameters (`Node[{ M, R }]`, `fails E | F`) has to contain an element that is not written out in it, the element goes into the first parameter whose limits allow it, unless another constraint already puts it into one, and not always into the first one. This decides `[open.list]` #28 and accepts correct programs that are now rejected with E3201, E4301 or E4302. Adopted in the proposal `set-parameter-choice` (emela-lang/spec#139).

## 2026-12-30 (Std.Command, how long the end of this process waits after SIGKILL)

- `[api.std.command]`: When a signal ends this process, or when the launch ends, `SystemCommand` MAY stop waiting for a program an implementation-defined time after it has sent SIGKILL. When a fiber is interrupted, it waits until all of the program has ended, as today. Adopted in the proposal `command-exit-wait` (emela-lang/spec#119).

## 2026-12-30 (An effect alias as an argument)

- `[effect.use]`, `[effect.escape]`, `[lsp.code-action]`, `[diag.list]`: - An effect alias can be written as an argument of a call: `drain(q)` after `q <- Queue[Int]`. - It is a short form of the named item `x = E` (`bind-by-name-provider`, spec#37): `drain(q)` means `with h = Queue[Int] { drain(h) }`, where h is a fresh name. - Types, R and the check that the capability does not leave the call (E4405) follow from that form. The proposal adds no typing rule. ```emel fn drain(q: use Queue[Int]) -> Int { q.try_take() match { Some(n) -> n + drain(q) None -> 0 } } fn rest() -> Int uses { Queue[Int] } { q <- Queue[Int] _ = q.try_offer(1) drain(q) } ``` Adopted in the proposal `effect-alias-argument` (emela-lang/spec#100).

## 2026-12-30 (A lint for self calls that only look like tail calls)

- `[fn.loop]`, `[diag.list]`: `emela lint` reports a call of a function to itself that looks like a tail call but is inside the target of an `escape` or the body of a `with`, where it is not guaranteed not to consume stack (W3102). `[fn.loop]` already says that the linter warns about it, but gives neither a code nor a definition of "looks like a tail call". This proposal adds both. Adopted in the proposal `lint-self-call-not-guaranteed` (emela-lang/spec#121).

## 2026-12-29 (Provide an effect or a label in a with: `X by S`)

- `[module.resolution]`, `[effect.use]`, `[effect.with]`, `[effect.layer]`, `[effect.label]`, `[type.rules]`, `[trait.builtin]`, `[kw.contextual]`, `[grammar.decl]`, `[grammar.expr]`, `[glossary.terms]`, `[lsp.hover]`, `[lsp.completion]`, `[diag.list]`, `[open.next]`: - The item `L by P` of a with becomes `X by S`. X is an effect or a label. S, the source, is a handler or a handler member to open, an effect or a label, or a capability. The item provides X by name with the handler that S denotes. - An effect can now stand on the left of `by` (`Console by AuditLog`), and a capability on the right (`Console by log`). The second is item 1 of emela-lang/spec#19. - The label item without `by` (`L`), the named label item (`x = L by P`) and `default` are removed. `with L` is written `with E by L`. - The declaration of a label, `effect L of E`, stays. `default` is removed from it. - `use L` is no longer a type: nothing makes a capability of a label. ```emel effect AuditLog of Console effect DebugLog of Console fn report() -> () uses { AuditLog, DebugLog } { with Console by AuditLog { audit() } # was: with AuditLog { audit() } with Console by DebugLog { debug() } } fn main() { with SystemConsole, AuditLog by FileLog(path: "audit.log"), DebugLog by Console { report() } } ``` Adopted in the proposal `remove-labels` (emela-lang/spec#74).

## 2026-12-29 (Markup, trees of calls in .emelx files)

- `[intro.experimental]`, `[lex.source]`, `[module.name]`, `[fn.markup]`, `[grammar.markup]`, `[fmt.markup]`, `[lsp.capabilities]`, `[lsp.navigation]`, `[lsp.completion]`, `[target.js.module]`, `[pome.lock]`, `[diag.bands]`, `[diag.list]`: In a file with the extension `.emelx`, a tree of calls can be written as markup. An element is a call of the fn that its tag names, and nothing else. The compiler knows no tag, no attribute and no library. It lands as the experimental feature `markup`. ```emel import Html.{a, div, each, h1, li, text, ul} fn page(user: String, items: List[String]) -> String { <div class="page"> <h1>Hello, #{user}</h1> <ul>{each(items, |item| <li>#{item}</li>)}</ul> <a href="/about">About</a> </div> } ``` means ```emel fn page(user: String, items: List[String]) -> String { div(class: || "page", children: [ || h1(children: [|| text("Hello, #{user}")]), || ul(children: [|| each(items, |item| li(children: [|| text("#{item}")]))]), || a(href: || "/about", children: [|| text("About")]), ]) } ``` The design and most of the implementation are those of the branch `experiment-emelx` of emela-lang/emela, by Alliana. This proposal puts them into the form of the specification. Adopted in the proposal `markup` (emela-lang/spec#106).

## 2026-12-29 (Std.Command, running other programs)

- `[lib.layers]`, `[api.std.command]`, `[api.std.process]`, `[target.wasm.external]`: Adds `Std.Command` to the platform layer of std. Its effect `Command` has one operation, `run`, which starts another program, waits until it ends, and returns how it ended and what it wrote. ```emel import Std.Bytes import Std.Command.{Command, CommandFailure, OutputTooLarge, ProgramNotFound, UnexpectedExit} Adopted in the proposal `std-command` (emela-lang/spec#39).

## 2026-12-29 (A named item binds the capability that provides an effect by name)

- `[grammar.decl]`, `[effect.with]`, `[effect.use]`, `[effect.handler]`, `[effect.escape]`, `[effect.label]`, `[effect.host]`, `[effect.external]`, `[type.rules]`, `[dyn.with]`, `[module.resolution]`, `[task.group]`, `[task.background]`, `[glossary.terms]`, `[lsp.code-action]`, `[diag.list]`: - A named item of a with can be written as `x = E`, where E is an effect or a label. It binds x to the capability that provides E by name at the item, under a new identity that this with makes. For a label L of E, x has the type `use E` of its underlying effect (`[effect.label]`). - The item does not open a handler: it runs no init and no release. The identity x ends with this with, as the capability of any other named item does: x cannot leave the with (E4405), although the capability lives longer. One capability can then have several identities. - As every named item, it provides nothing by name (`[effect.with]`). It requires E, which an item without a name of the same with can provide, as for the requirements of the other items. - It is the counterpart of `X by S` (`remove-labels`, emela-lang/spec#74): `with Console by log` provides a capability by name, and `with log = Console` binds a by-name provider as a capability. - It replaces `x = use E` (W4401, a compile error from 0.30) where x is passed as an argument or stored, and the helps of W4401, E4404 and E5003 name it. - Built-in handlers that have the name of their effect (`State`, `Tasks`, `Semaphore`, `Queue`, `Generator`) already require parentheses to open (`item-parentheses`, `[module.resolution]`), so in a named item without parentheses (`with sem = Semaphore`, `with tasks = Tasks`, `with q = Queue[Int]`, `with s = State[Int]`) the name refers to the effect and binds. - The change lands in 0.30. Adopted in the proposal `bind-by-name-provider` (emela-lang/spec#37).

## 2026-12-28 (Tail position in escape arms)

- `[fn.loop]`, `[diag.list]`: The body of each arm of an `escape` expression in tail position becomes a tail position (`[fn.loop]`). Self tail calls in an `escape` arm are therefore guaranteed not to consume stack on every target (`[target.tail-call]`), and a `loop` expression MAY call its own name in an arm of an `escape` in tail position instead of being rejected with a compile error (E3111). The target expression of `escape` and the guards of its arms remain non-tail positions. Adopted in the proposal `escape-arm-tail-position` (emela-lang/spec#22).

## 2026-12-28 (emela lint, which applies the quick fixes of the language server)

- `[cmd]`, `[cmd.lint]`, `[module.pub-signature]`, `[lsp.project]`, `[lsp.code-action]`, `[diag]`, `[diag.list]`: `emela lint` improves how code is written, using the result of type checking. It checks what `emela check` checks, and also reports lints: remarks on how a correct program is written. With `--fix` it applies, to the whole project, the quick fixes of the language server that are safe to apply without asking. The edits are defined in one place, `[lsp.code-action]`, so an editor and the command give the same result. The first lint is for the omitted annotations of a `pub fn`. Adopted in the proposal `lint-command` (emela-lang/spec#77).

## 2026-12-27 (State as an item of a with)

- `[effect.state]`, `[effect.decl]`, `[module.resolution]`, `[trait.builtin]`, `[dyn.memory]`, `[lib.layers]`, `[api.std.state]`, `[api.std.console]`, `[api.std.http]`, `[api.test-handlers]`, `[open.next]`: - The bundled core gets a built-in handler `State[S](initial: S)` with the name of its effect. `with count = State(0) { ... }` opens a new state, and `count` is its capability. Without a name, `with State(0) { ... }` provides `State[Int]` by name. - The value of the state at the end is read in the body (`count.get()`). The with returns the value of its body, as any with does. - `State.run` is deprecated, and removed after one minor version. - The test handlers of std keep requiring State by name. A test lists them with an item `State(...)` without a name in the same with. ```emel with hits = State(0), misses = State(0) { work(hits, misses) } ``` Open proposals that touch the same ground: spec#37 (`bind-by-name-provider`, the meaning of `with x = State[Int]`), spec#36 (`init-provide`), spec#39 (`std-command`, whose TestCommand keeps its state in State), spec#40 (`block-decorator`, which names `State.run` among the wrappers it flattens) and spec#17 (`label-no-capability`). The adopted `item-parentheses` requires parentheses on an item that makes something, and `State(...)` always has them, since it always takes an argument. Adopted in the proposal `state-handler` (emela-lang/spec#54).

## 2026-12-26 (Tasks and Queue, without Async and Deferred)

- `[diag.list]`, `[glossary.terms]`, `[kw.annotation]`, `[module.resolution]`, `[effect.decl]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.async]`, `[effect.state]`, `[effect.label]`, `[effect.host-access]`, `[type.fn]`, `[type.rules]`, `[trait.builtin]`, `[task]`, `[task.basic]`, `[task.group]`, `[task.background]`, `[task.combinators]`, `[task.interrupt]`, `[task.cause]`, `[task.semaphore]`, `[task.queue]`, `[task.deferred]`, `[dyn.memory]`, `[lib.layers]`, `[lib.http-service]`, `[api.std.clock]`, `[api.std.task]`, `[api.std.semaphore]`, `[api.std.queue]`, `[api.std.deferred]`, `[target.js.event-loop]`, `[lsp.completion]`, `[lsp.code-action]`: `Task.Group` is renamed `Tasks`, `join` waits as a suspend operation of Tasks, Deferred is removed in favour of Queue, nothing in this chapter requires Async any more, and a task no longer uses its own group or background. The rest of Background, and Semaphore, stay as they are. ```emel import Std.Task.{Tasks} fn load_profile(id: Int) -> Profile uses { Http } { with tasks = Tasks() { user = tasks.start(|| fetch_user(id)) orders = tasks.start(|| fetch_orders(id)) Profile(user: user.join(), orders: orders.join()) } } ``` Adopted in the proposal `concurrency-primitives` (emela-lang/spec#62).

## 2026-12-26 (Exhaustion and the order of tasks, without the event loop of the host)

- `[glossary.context]`, `[glossary.terms]`, `[error.defect]`, `[task.basic]`, `[task.group]`, `[task.background]`, `[task.interrupt]`, `[task.semaphore]`, `[ext.call]`, `[ext.c-host]`, `[test.command]`, `[dyn.with]`, `[dyn.error]`, `[dyn.defect]`, `[dyn.suspend]`, `[lib.layers]`, `[lib.http-service]`, `[api.std.process]`, `[target.unspecified]`, `[target.js.host]`, `[target.js.module]`, `[target.js.outcome]`, `[target.js.start]`, `[target.js.abort]`, `[target.js.event-loop]`, `[target.native.run]`, `[target.native.event-loop]`, `[target.native.export]`, `[target.wasm.run]`, `[cmd.build]`, `[cmd.profile]`, `[cmd.test.outcome]`: How a program ends when nothing can run, and in which order tasks run, are defined by what waits for what, not by the event loop of the host. - Code that is no longer needed is closed: it is interrupted (`interrupted`), as today. When nothing can run and nothing can wake what waits, it is exhaustion, a defect. A with finds it for the code inside it (local exhaustion); the runtime finds it when the host reports that it will deliver no more completions (global exhaustion). The defect lists what each task waits for. - On one thread, a task runs until it waits, and the tasks that can run run in the order in which they became able to run. The runtime no longer switches tasks for fairness. ```emel fn main() -> () fails QueueClosed { with a = Queue[Int](capacity: 1), b = Queue[Int](capacity: 1), group = Task.Group() { t = group.start(|| { x = a.take() b.offer(x) }) _ = group.start(|| { y = b.take() a.offer(y) }) t.join() } } # emela 0.29.2 (JS): `interrupted`, exit code 130 # with this proposal: # defect: deadlock # note: the body waits in `join` # note: a task waits in `take` of `a` # note: a task waits in `take` of `b` # exit code 101 ``` Without `t.join()` the body ends at once, the group closes the two tasks, and the program ends with 0, today and with this proposal: that is closing, not exhaustion. Adopted in the proposal `exhaustion` (emela-lang/spec#61).

## 2026-12-26 (emela compiler, the stages of the compiler for build tools)

- `[cmd]`, `[cmd.compiler]`, `[cmd.test.events]`, `[diag]`: Adds the command `emela compiler` for build tools. `check` only checks, and `emit` stops after it has written the output. Both write their result as one JSON object to standard output, and neither starts a C compiler, a JS host or wasmtime. ```sh emela compiler check emela compiler emit --target native --out-dir out emela compiler emit --tests --filter parse ``` Adopted in the proposal `compiler-command` (emela-lang/spec#41).

## 2026-12-26 (Generators, for, and handlers without resume)

- `[diag.list]`, `[glossary.context]`, `[glossary.terms]`, `[grammar.lex]`, `[grammar.decl]`, `[grammar.expr]`, `[intro.premises]`, `[kw]`, `[kw.reserved]`, `[kw.future]`, `[kw.non-keyword]`, `[kw.annotation]`, `[module.resolution]`, `[fn.loop]`, `[error.defect]`, `[effect.decl]`, `[effect.use]`, `[effect.handler]`, `[effect.async]`, `[effect.host]`, `[type.rules]`, `[trait.builtin]`, `[task]`, `[task.group]`, `[ext.call]`, `[ext.c-host]`, `[dyn.suspend]`, `[dyn.memory]`, `[lib.layers]`, `[open.list]`, `[target.unspecified]`, `[target.js.abort]`, `[fmt.block]`, `[lsp.completion]`, `[lsp.code-action]`, `[cmd.test.outcome]`, `[api.std.generator]`, `[api.std.seq]`: A generator is a computation that produces values one at a time: it stops where it yields a value and is continued by `next`. It yields through a capability that it is given (`out.yield(x)`). A program uses generators through `for` and the functions of `Std.Seq`, or steps them with `next`. The implementation of a suspend fn operation returns its result as a value, and no longer receives `resume`. ```emel Adopted in the proposal `generator` (emela-lang/spec#60).

## 2026-12-26 (The capabilities given to a handler are in the R of the with that opens it)

- `[glossary.context]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.layer]`, `[type.rules]`, `[lsp.hover]`: A handler can hold, in a field, a capability that an enclosing with made (`handler IntQueueSink(queue: use Queue[Int])`). Today, calling an operation of it through `self` adds nothing to the requirements of the handler, so the R of the with that opens the handler does not show that its body may wait for that capability. This proposal adds the capabilities in the arguments given to the init to the R of the with that opens the handler, in the same way as the capabilities that a closure captures are part of its R. ```emel import Std.Queue.{Queue, QueueClosed} import Std.Task.{Task} effect IntSink { suspend fn put_int(n: Int) -> () fails QueueClosed } handler IntQueueSink(queue: use Queue[Int]): IntSink { init(queue: use Queue[Int]) { Self(queue:) } suspend fn put_int(n, resume) { self.queue.offer(n) resume(()) } } fn main() -> () fails QueueClosed { with q = Queue[Int](capacity: 1), group = Task.Group() { _ = group.start(|| { with IntQueueSink(queue: q) { # today: R of this with is {}; with this proposal: { q } s <- IntSink s.put_int(1) s.put_int(2) # waits until the other task takes from q } }) _ = group.start(|| { _ = q.take() _ = q.take() }) } } ``` Adopted in the proposal `handler-field-capability` (emela-lang/spec#58).

## 2026-12-26 (The host effect Io, and pure fn)

- `[glossary.terms]`, `[kw.contextual]`, `[kw.non-keyword]`, `[module.resolution]`, `[module.pome]`, `[grammar.decl]`, `[effect.decl]`, `[effect.with]`, `[effect.async]`, `[effect.state]`, `[effect.host]`, `[effect.host-access]`, `[effect.external]`, `[type.inference]`, `[type.effect-bound]`, `[trait.builtin]`, `[ext]`, `[ext.decl]`, `[ext.call]`, `[ext.boundary]`, `[ext.export]`, `[test.constraints]`, `[lib]`, `[lib.prelude]`, `[lib.layers]`, `[api.prelude]`, `[lib.http-service]`, `[api.std.process]`, `[api.std.clock]`, `[api.std.http]`, `[api.std.tcp]`, `[api.std.platform]`, `[fmt.io]`, `[fmt.signature]`, `[lsp.hover]`, `[lsp.code-action]`, `[target.impl-hint]`, `[diag.bands]`, `[diag.list]`, `[open.list]`, `[open.next]`: - A new host effect `Io` records in R that a computation may reach the host. A call of an external function adds it unless the function is declared `pure fn`. Only the entry provides it, and a with does not remove it, as for `Async`. A set that has Async has `Io` too, so `uses { Async }` stands for both. - `pure fn` replaces `uses {}` as the declaration of an external function without host side effects. `uses {}` on an external function that is not a `suspend fn` keeps that meaning, with the warning W5001, until the minor version after the one that adds `Io`, and is then a compile error. - The callbacks of a pure fn are Pure, a new built-in constraint on effect sets: the set has no effect, only host kinds. - No rule that asks for a pure function changes. With `Io` in R, those rules (the value of a const, the arguments of a layer item, a function type written with `uses {}`, the function types inside declarations, trait functions) reject a function that reaches the host, which they accept today. - `dbg` gets `Io` in its type: it writes to standard error in every build, so pure code can no longer call it. ```emel @external(js, "Math.sin") pure fn sin(x: Float) -> Float # adds nothing fn roll() -> Int uses { Io } { # Random is removed by the with, and Io is not with SystemRandom { random <- Random random.int() } } ``` Adopted in the proposal `host-side-effects` (emela-lang/spec#56).

## 2026-12-26 (Flags of EMELA_CC_ARGS are outside the rules of [target])

- `[target]`, `[target.native.cc]`: `[target]` requires the same program to give the same observable results on every target. A flag in `EMELA_CC_ARGS` can break this for the native executable (`-ffast-math` turns `0.0 / 0.0` into `1.0`, and makes `dbg` of an infinity end abnormally). This proposal says that `[target]` does not hold for an executable built with a flag that changes how the emitted C and the runtime are compiled or linked, without listing those flags. Adopted in the proposal `cc-args-outside-target` (emela-lang/spec#55).

## 2026-12-26 (Parentheses on the items of a with that make or run something)

- `[diag.list]`, `[grammar.decl]`, `[grammar.expr]`, `[module.resolution]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.layer]`, `[effect.label]`, `[task.group]`, `[task.combinators]`, `[task.deferred]`, `[task.queue]`, `[ext.decl]`, `[test]`, `[lib.layers]`, `[lib.http-service]`, `[api.std.process]`, `[api.std.platform]`, `[lsp.code-action]`: - An item has parentheses when something is made or run for it, also without arguments: a handler that has an init (`with PrimaryDb()`), a layer (`with AppBase()`), a handler member (`with Files.Scratch()`) and a built-in handler (`with tasks = Task.Group()`). - A handler that has no init, fields or release only provides its effects, and is written without parentheses, as now: `with ConsoleLogger`, `L by FileLog`. So are a label and an effect: `with L`, `L by E`. - The name of a built-in handler that is also the name of its effect (`Queue`, `Deferred`, `Semaphore`) means the handler when parentheses follow, and the effect otherwise. Adopted in the proposal `item-parentheses` (emela-lang/spec#35).

## 2026-12-26 (Rootstock, the modules of the bundled sources only)

- `[kw.annotation]`, `[module.name]`, `[module.resolution]`, `[module.pome]`, `[lib.layers]`, `[lib.api-rules]`, `[api]`, `[api.string]`, `[lsp.completion]`, `[cmd.lib-dir]`, `[diag.list]`: The bundled sources get a place for what the standard library is built on and programs must not touch: the modules under `Rootstock` (`Rootstock.Runtime`). Only the bundled core and std can import them; for every other module they do not exist. The attribute `@internal` is removed, because a module under `Rootstock` does what it did. ```emel # std/queue.emel, a bundled source import Rootstock.Runtime # src/main.emel, a program import Rootstock.Runtime # error[E2004]: undefined module `Rootstock.Runtime` ``` | Part | Modules | Who can use it | |---|---|---| | core | The Prelude, `List`, `String`, ... | Every module, without an import | | core | Under `Rootstock` (`Rootstock.Runtime`) | The bundled core and std, through an import | | std | Under `Std` (`Std.Queue`) | Every module, through an import | Adopted in the proposal `rootstock` (emela-lang/spec#64).

## 2026-12-17 (any and all for Map and Set)

- `[api.std.map]`, `[api.std.set]`: `Map.any`, `Map.all`, `Set.any` and `Set.all` tell whether some element, or every element, of the collection satisfies a predicate. They stop as soon as the result is decided. The predicate of Map takes the key and the value. ```emel ready = jobs.all(|_, job| job.done) has_admin = users.any(|name, _| name.starts_with("admin")) ``` Adopted in the proposal `map-set-any-all` (emela-lang/spec#28).

## 2026-12-17 (Remove postfix ! and ? on Bool)

- `[intro.experimental]`, `[fn.operator]`, `[error.escape]`, `[error.fails]`, `[type.rules]`, `[lib.prelude]`, `[lib.api-rules]`, `[api.bool]`, `[diag.list]`: Removes `Bool` from the experimental feature `option-error-operators` (`[intro.experimental]`): postfix `!` applies only to `Option` and `Result`, `expr?` converts only `Option.Missing` into `Option`, and the error `Bool.Unmet` is removed, with E3206 and E3207, which exist only for it. A condition that fails with a given error is written with `if` (`if !cond { fail e }`) or an ensure statement (`ensure cond instead { fail e }`), and a conjunction with `&&` or `List.all`. Adopted in the proposal `remove-bool-divert` (emela-lang/spec#27).

## 2026-12-16 (ensure statements)

- `[intro.experimental]`, `[grammar.expr]`, `[lex.continuation]`, `[kw.reserved]`, `[kw.future]`, `[fn.block]`, `[fn.ensure]`, `[fn.loop]`, `[dyn.order]`, `[fmt.block]`, `[diag.list]`: `ensure c instead { B }` and `ensure P = v [where g] instead { B }` are statements: the pattern form is a binding whose pattern need not match, with `instead` giving the value of the block in place of its rest, and the Bool form checks a Bool condition in the same way. Defined by a rewrite into an if or a match whose body is the rest of the block, an ensure statement guarantees its condition to the rest (the reach of a binding's names), leaves only the block it is written in (no `return`), and adds no typing rule or run-time mechanism. It lands as the experimental feature `ensure`. `ensure` and `instead` are added to `[kw.future]` (W1001 until 0.30, reserved from 0.30) and are reserved words immediately when the feature is enabled. Adopted in the proposal `ensure` (emela-lang/spec#15).

## 2026-12-13 (Unsigned integer types as the experimental feature unsigned-int)

- `[intro.experimental]`, `[data.basic]`, `[lib.prelude]`, `[api.uint8]`, `[api.uint]`, `[api.uint64]`, `[api.std.dynamic]`, `[api.std.dynamic.number]`, `[api.std.shape]`, `[ext.c-host]`: The unsigned integer types UInt8, UInt and UInt64 land in 0.29.2 as the experimental feature `unsigned-int`, and become stable in 0.30.0. A module whose Pome does not enable the feature does not find the Prelude types, the core modules `UInt8`, `UInt` and `UInt64`, the functions of `Std.Dynamic` and `Std.Dynamic.Number` for them, or the variants `UInt8`, `UInt` and `UInt64` of `Shape`, and its matches on `Shape` do not count those variants. Only the names are hidden: a value of these types from another Pome is typed and passed as usual. On the native target, an external `suspend fn` that returns UInt8, UInt or UInt64 completes with `em_complete_uint8`, `em_complete_uint` or `em_complete_uint64` (#1026). Amends the proposal `unsigned-int` (#1021).

## 2026-12-12 (Postfix ? and ! operators between values and fails)

- `[glossary.terms]`, `[intro.experimental]`, `[kw.non-keyword]`, `[grammar.expr]`, `[fn.operator]`, `[error.fail]`, `[error.escape]`, `[error.fails]`, `[error.not]`, `[type.rules]`, `[trait.builtin]`, `[lib.prelude]`, `[lib.api-rules]`, `[api.prelude]`, `[api.option]`, `[api.bool]`, `[api.result]`, `[fn.loop]`, `[dyn.order]`, `[diag.list]`, `[fmt.space]`: Adds postfix `!`, the divert operator (converting `Option`, `Result`, and `Bool` values into `fails` via `match` and `fail`), and postfix `?`, the rejoin operator, in two forms that convert one error of an expression via `escape`: `expr?` converts `Option.Missing` into `Option` and `Bool.Unmet` into `Bool`, and `expr?T?` converts the error `T` named between the two `?` into `Result`. A minimal Prelude `Result[A, E]` type and the error types `Option.Missing` and `Bool.Unmet`, declared in the modules `Option` and `Bool` rather than in the Prelude, come with them. No new control-flow exit path, run-time change, marker trait, associated types, or higher-kinded types are introduced. The feature lands as the experimental feature `option-error-operators` (`[intro.experimental]`). Adopted in the proposal `option-error-operators` (#1034).

## 2026-12-12 (Function-level delegation with by in impl and handler)

- `[kw.contextual]`, `[trait.impl]`, `[effect.handler]`, `[type.rules]`, `[grammar.decl]`, `[fmt.decl]`, `[diag.list]`: - An fn of an `impl` and an operation of a `handler` (including the operations of an inner handler) can be written `by e` instead of a parameter list and a body `{ ... }`. `fn name by e` is the fn whose body is one call with `e` as the callee; the parameters come from the declaration (the function of the `trait`, the operation of the `effect`). - The call takes one of three forms, decided by `e`. When `recv.f` finds a function by the method lookup ((2) and (3) of `[type.rules]`), it is the method call `recv.f(...)` (a method reference, which does not pass `self` as an argument). When `x.op` is an operation of a capability value, it is the operation call (`[effect.use]`). Otherwise it is a call of the function value of `e`. The method reference allows, on the right of `by` only, a `recv.f` that is E3106 in any other expression. - Delegating a whole `type`, `enum`, `error`, `impl` or `handler` is out of scope. Delegation starts at the level of a single function, whose meaning is local and explicit. Adopted in the proposal `fn-delegation-by` (#1029).

## 2026-12-08 (Parameters of fns in impls and handlers are patterns)

- `[grammar.decl]`, `[fn.decl]`, `[fn.block]`, `[type.fn]`, `[trait.impl]`, `[effect.handler]`, `[diag.list]`: A parameter of an fn in an impl or in a handler is written as a parameter of an anonymous function is: a pattern, optionally followed by a type, which MUST be the type that the declaration gives (`fn insert((key, value), m)`, `fn on_event(_)`, `fn eq(self, other: Self)`). These fns implement a trait fn or an effect operation declared elsewhere, which gives the labels of named arguments, so their parameter names are labels of nothing and the reason that limits parameters to names does not apply. The parameters of declarations (top-level fns, local fns, trait fns, effect operations, handler members, init) stay names. Adopted in the proposal `implementation-param-patterns` (#1030).

## 2026-12-08 (More words reserved for the future)

- `[kw.future]`, `[diag.list]`: More words are added to the words reserved for the future (`[kw.future]`), so that from 0.30 they can no longer be used as identifiers. No syntax is added. The description of `[kw.future]` states what its words are kept for: syntax in a later version, or a diagnostic that shows how the same thing is written. A word can be kept for the diagnostic alone, when no syntax for it is planned. The words added are `finally`, `break`, `continue`, `for`, `null`, `nil` and `typeof`. A word whose mistaken form cannot be read as anything else, such as `switch x { ... }`, is not reserved; a diagnostic can recognize that form. A word that would belong to a form whose other words are reserved already is added even so. Adopted in the proposal `future-reserved-words` (#950).

## 2026-12-08 (Parameters and handler members for layers)

- `[effect.decl]`, `[effect.use]`, `[effect.with]`, `[effect.layer]`, `[grammar.decl]`, `[type.rules]`, `[dyn.with]`, `[lsp.hover]`, `[diag.list]`: - A `layer` is redefined as a declaration that bundles items to be opened together when the layer is opened in a `with` or in another `layer`, rather than a static list of handlers. - A `layer` MAY declare parameters (`layer AppLive(db_url: String, kv: String) { ... }`), including parameters of capability types (`use E`) and capability-bound types. Arguments are passed when the layer is opened (`with AppLive(db_url: url, kv: "cache") { ... }`) and MAY be referenced in the pure argument expressions of its items. - An item of a `layer` MAY open a handler member, either by effect name (`Files.Open(path: conf)`) or through a capability parameter of the layer (`fs.Scratch()`), providing the member's effects by name as an unbound handler member item does in `with` (`unbound-member-item`, #895). E4105 no longer applies to handler members in a layer. - Hover on a `layer` (`[lsp.hover]`) shows its parameters, its handler member items without arguments, and an `init fails E` line when the `init`s of its items can fail. - Label items (`L`, `L by P`, `L.M(...)`), named items (`x = ...`), type parameters on layers, and mandatory parentheses for zero-parameter layers (`with AppBase()`) are out of scope of this proposal. Adopted in the proposal `layer-parameters` (#999).

## 2026-12-08 (Reading the bundled core and std from a directory for development)

- `[cmd.lib-dir]`, `[cmd.doctor]`, `[lib.layers]`, `[lsp.bundled-source]`: A new environment variable `EMELA_LIB_DIR` names a directory that holds the sources of the bundled core and std. When it is set, every command reads core, std and their host files from that directory instead of the copies built into the compiler. It is meant for developing core and std: a change to a `.emel` file takes effect without building the compiler again. Adopted in the proposal `lib-dir` (#991).

## 2026-12-04 (Unsigned integer types UInt8, UInt and UInt64)

- `[data.basic]`, `[lex.literal]`, `[fn.operator]`, `[trait.builtin]`, `[ext.boundary]`, `[lib.prelude]`, `[lib.api-rules]`, `[api.int]`, `[api.int64]`, `[api.uint8]`, `[api.uint]`, `[api.uint64]`, `[api.std.dynamic]`, `[api.std.dynamic.number]`, `[api.std.shape]`, `[target.number]`, `[target.js.value]`, `[target.native]`, `[diag.list]`: Add three unsigned integer types to core: `UInt8` (8 bits), `UInt` (32 bits) and `UInt64` (64 bits). Like `Int` and `Int64`, they are Prelude types with arithmetic operators, comparisons, and Eq, Ord and Show, and overflow wraps around modulo 2^n. Conversions are never implicit; they are core functions, including conversions that read the bits of a signed value as they are (`UInt.from_int_bits`). `Int` and `Int64` also get `checked_sub`, and `Int64` gets `checked_add`. Making the elements of `Bytes` `UInt8` is a separate proposal that requires this one. Adopted in the proposal `unsigned-int` (#1021).

## 2026-12-04 (Parenthesized item lists for with)

- `[grammar.expr]`, `[effect.with]`, `[fmt.wrap]`: - A `with` expression MAY enclose its item list in parentheses (`with (item1, item2, ...) { body }`), both on a single line and across multiple lines. - Because rule 2 of `[lex.continuation]` treats line breaks inside `(` and `)` as continuations, parenthesized `with` item lists can span multiple lines and end with a trailing comma without changing lexical analysis. - A trailing comma is allowed in both forms (`with A, { ... }` and `with (A,) { ... }`), matching `[grammar.notation]`. - The formatter (`[fmt.wrap]`) collapses a `with` item list that fits on one line without parentheses or a trailing comma, and wraps a multi-item list that does not fit by enclosing it in parentheses, one item per line with a trailing comma. Adopted in the proposal `with-parenthesized-items` (#1000).

## 2026-12-04 (The costs of List operations)

- `[api.list]`, `[lib.layers]`: State in `[api.list]` how long each operation on a List takes, on every target. Building `[x, ..rest]` and matching `[x, ..rest]` take O(1) whatever the length of `rest`, and share `rest` without copying it. `append(xs, ys)` takes O(length of `xs`) and shares `ys`. The functions that walk a list take O(n), and none of them uses deeper stack as the list grows. This is the property that makes "add each element in front and reverse once at the end" the way to build a list, and today the specification does not state it. `[lib.layers]`, which states the costs of Map and Set, points to the costs of List. Adopted in the proposal `list-costs` (#959).

## 2026-12-04 (Variants qualified by the name of their enum)

- `[data.enum]`, `[module.resolution]`, `[diag.list]`: A variant can be written qualified by the name of its enum, with `.`: `Kind.Whitespace`, `PatKind.Wild`, `Lexer.Token.Word`. The variants of an enum are scoped under that enum, so two enums of one module MAY have variants with the same name. On the left of `.`, a module comes first: a name is looked up as an enum only when no module of that name is in scope. Every way of writing a variant that compiles now keeps its meaning. Adopted in the proposal `variant-qualified-by-type` (#987).

## 2026-11-29 (Quick fixes for E4001, E4006, E3105, W3101 and W3301)

- `[lsp.code-action]`: The language server offers quick fixes for five more diagnostics: E4001 stubs the missing operations of a handler with `todo()`, E4006 adds an init that makes `Self` with `todo()` for each field, E3105 adds `..` or the missing fields to a constructor pattern, W3101 removes an unreachable arm, and W3301 removes an unused trait from `derive`. Adopted in the proposal `lsp-quickfixes` (#983).

## 2026-11-29 (Go to the definitions in the bundled core and std)

- `[lsp.navigation]`, `[lsp.bundled-source]`: `textDocument/definition` and `textDocument/typeDefinition` return locations in the bundled core and std. The server writes their sources, read-only, under `~/.emela/bundled/<version>/`, points into those files, and answers requests in an opened copy from the bundled modules. Adopted in the proposal `lsp-bundled-definition` (#893).

## 2026-11-29 (Write the guard of an arm with where)

- `[kw]`, `[kw.reserved]`, `[kw.future]`, `[grammar.expr]`, `[fn.match]`, `[lib.api-rules]`, `[fmt.io]`, `[fmt.block]`, `[lsp.code-action]`, `[diag.list]`: The guard of a match or escape arm is written after `where` instead of `if`: `Circle(radius:) where radius > 0.0 -> ...`. `where` moves from the words reserved for the future (`[kw.future]`) to the reserved words (`[kw.reserved]`). The meaning of a guard does not change. Until 0.30, a guard written with `if` keeps its meaning and is reported with a warning (W1401); from 0.30 it is a compile error (E1406). `emela fmt` rewrites `if` to `where`, and the language server offers the rewrite as a quick fix. Adopted in the proposal `match-guard-where` (#953).

## 2026-11-29 (The value of a handler is made only with Self)

- `[effect.handler]`, `[lsp.code-action]`, `[diag.list]`: - Inside the init of a handler, its value is made only with `Self(...)` (`Self` for a handler without parentheses, `Self()` for `handler H()`). The name of a handler no longer stands for its value: it neither makes the value nor matches it in a pattern. The name of a handler is then written only to open it (an item of a with or a layer, the right of `by`) and to refer to its declaration (import, `pub`). - Until 0.30, writing the name of a handler for its value is deprecated and keeps its meaning: a constructor or a record update in its init (W4001), and a constructor pattern (W4002). From 0.30 they are compile errors (E4014, E4015). A constructor is rewritten by replacing the name with `Self`, a record update by listing the fields in `Self(...)`, and a pattern by reading the fields with `.`. - For an inner handler, and for a pattern of a handler without parentheses, the implementation already rejects the name, so these are compile errors at once, without a deprecation. Adopted in the proposal `handler-value-by-self` (#907).

## 2026-11-29 (The loop expression)

- `[glossary.terms]`, `[kw]`, `[kw.reserved]`, `[kw.future]`, `[module.resolution]`, `[fn.decl]`, `[fn.args]`, `[fn.loop]`, `[effect.with]`, `[type.inference]`, `[type.rules]`, `[grammar.expr]`, `[diag.list]`: A new expression `loop name(p1: e1, p2:, ...) [signature] { body }` defines a function that only calls itself in tail position, and calls it in place with the initial values `e1, ...`. The parameter types are inferred from the initial values and the body. The name is visible only inside the body, and can be written only as the callee of a call in tail position of the body; every other use, including a call inside the target of `escape` or the body of `with`, is a compile error. The expression adds nothing that a local fn cannot express, and generates the same code as the local fn; it turns the writer's intent that a recursion is a loop into something the compiler checks. Adopted in the proposal `loop-expression` (#909).

## 2026-11-29 (Handler members can be opened by items without a name and on the right of `by`)

- `[grammar.expr]`, `[module.resolution]`, `[effect.decl]`, `[effect.use]`, `[effect.with]`, `[effect.label]`, `[type.rules]`, `[dyn.with]`, `[lsp.hover]`, `[diag.list]`: - An item of a with that opens a handler member (`Files.Open(p)`, `fs.Open(p)`, `Audit.Open(p)`) can be written without a name. It opens the handler as the named form does, and provides by name in the body the effects after the colon of the declaration of the handler member (ReadFile for `handler Open(path: String): ReadFile`). E4105 no longer applies to it. - After `named-item-not-by-name` (#863), whether an item of a with provides its effect by name depends only on whether the item has a name, except that an item opening a handler member must have one. This proposal removes the exception: every item without a name provides its effects by name, and every named item makes a capability and provides nothing by name. - The right side of `by` can open a handler member (`Source by Files.Open(p)`, `Source by fs.Open(p)`, and `x = Source by Files.Open(p)`), as it can open a handler (`Source by HostFile(path: p)`). The handler opened is provided under the label on the left (Source), as a handler H is in `L by H`. In the grammar, the right side of `by` becomes a supply, the same as the left side of an item. - The other cases of E4105 (a handler member as an item of a layer, a bound layer, a bound label item that makes no handler) are unchanged. A handler member as an item of a layer is left to a change of layers (Alternatives). Adopted in the proposal `unbound-member-item` (#895).

## 2026-11-29 (A sampling profiler for emela build, run and test)

- `[cmd.profile]`, `[cmd.build]`, `[cmd.test.target]`, `[target.native.output]`, `[target.native.cc]`, `[target.native.run]`, `[diag.list]`: `emela run --profile` and `emela test --profile` run the program under a sampling profiler of the operating system and report where its time goes, by Emela function. `emela build --profile` makes the same build without running it, with symbols named after Emela functions, for any profiler the user runs. The first version supports only the native target. The profile is taken from the same optimised code that `emela run` runs, so it answers both "which of my functions is slow" and "what did the compiler make of them". Adopted in the proposal `profile` (#945).

## 2026-11-29 (Guards, the operand of `!` and the expression of assert are positions with the expected type Bool)

- `[fn.match]`, `[fn.operator]`, `[test.assert]`, `[type.rules]`: The guard of a match or escape arm, the operand of `!` and the expression of `assert` are positions with the expected type Bool (`[type.rules]`). This rule already holds for the condition of an if (`[fn.if]`). The type of each of these positions is therefore Bool or Never. The E and R of a guard flow into the match or escape it belongs to. The compiler does all of this already, so no program changes meaning. A question raised in #908, whether a condition whose type is Never should be a compile error so that if, `&&` and `||` are defined by their rewrite into a match alone, this proposal answers no: a condition of type Never stays accepted (Alternatives). Adopted in the proposal `guard-type` (#956).

## 2026-11-25 (External functions as an effect of their module)

- `[effect.external]`, `[effect.decl]`, `[effect.handler]`, `[ext]`, `[ext.decl]`, `[ext.call]`, `[ext.boundary]`, `[module.pome]`, `[diag.list]`: Calling an external function with host side effects adds `External`, a built-in effect of the module that declares the function, to R, and only the bodies of the handlers of that module remove it: a value that calls an external function can be carried anywhere, but called only inside those handlers, so rule 2 of `[ext.call]` becomes a type rule. E0407 is retired, so private fns can call external functions, and E0237 is retired, so an `@external` fn MAY be pub in every Pome: in another module it keeps the External of the module that declares it. External is never written in the declaration of an external function, and one declared with `uses {}` that is not a `suspend fn` stays pure. Adopted in the proposal `external-effect` (#820).

## 2026-11-25 (Bytes at the boundary of the native target)

- `[ext.boundary]`, `[ext.c-host]`, `[target.native.export]`, `[diag.list]`: Give `Bytes` a C form at the boundary of external functions and exported functions on the native target: a parameter is a pointer and a length, a return value is a struct `em_bytes` of a pointer allocated with `malloc` and a length, and an external `suspend fn` completes with `em_complete_bytes`. E0443 then covers only Array. The C form of Bytes is decided apart from callbacks (`[open.list]` #38). For an external `suspend fn`, the bytes of a Bytes or String parameter stay valid until the task completes, not only until the C function returns. Adopted in the proposal `native-bytes-boundary` (#877).
## 2026-11-25 (A named item does not provide its effect by name)

- `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.label]`, `[type.rules]`, `[task.group]`, `[dyn.with]`, `[diag.list]`: - An item of a with bound to a name (`with x = H`, `with x = L by H`) makes the capability x and nothing else. A named item no longer provides its effect by name. Only an item without a name provides its effect by name. - An item that opens a handler member already provides nothing by name (`[effect.with]`). With this proposal, the same rule holds for every item: a named item makes a capability and provides nothing by name, and an item without a name provides its effect by name. - A label item that makes no handler (`x = L`, and `x = L by P` where P is an effect) can no longer be bound (E0447). Under this proposal it would provide nothing and only fix x to a handler that it does not make. Two named items of the same label in one with are no longer E0432. - A with that binds a capability and leaves the uses of the effect by name to the outer withs can then be written as one item (`with replica = ReplicaDb`). Under the current rule, the same program needs a label declared for that purpose and two withs. - No form is added for a named item that also provides its effect by name. In std, examples and the tests, only tests of the current rule use a named item that way, and such a program is rewritten by removing the name and declaring an effect alias in the body (Compatibility). - The change lands in 0.29, with `capability-identity` (#732), so that the rules for capabilities change in one version. No warning is given ahead of it. Adopted in the proposal `named-item-not-by-name` (#863).

## 2026-11-25 (A background does not close)

- `[task.background]`, `[task.interrupt]`, `[api.std.task]`, `[lib.http-service]`: A `Task.Background` does not close. Its tasks can start siblings while the body runs, after a task has failed, and after the body has ended while the release waits for the tasks. The release waits for the tasks started while it waits as well, so no task outlives the with. A task started after the with was interrupted from outside is interrupted before it starts running: it ends without calling its function, and `on_failure` is not called for it. A start on a background is never a defect. Adopted in the proposal `background-never-closes` (#871).

## 2026-11-25 (Reading an offset with seconds in Instant.parse)

- `[api.std.instant]`: `Instant.parse` also reads an offset from UTC that has seconds, written `±HH:MM:SS` or `±HHMMSS`. Within one offset, either every field after the hour follows a colon or none does, and the second of the offset is 00 to 59, with no fraction. Every text that `parse` read before the change reads as the same Instant after the change. Adopted in the proposal `instant-offset-seconds` (#868).

## 2026-11-24 (Diagnostic codes in bands of 1000, and one code per kind of mistake)

- `[diag]`, `[diag.bands]`: The bands of diagnostic codes change from 100 codes per stage (E01xx to E09xx) to 1000 codes per stage (E1xxx to E9xxx), divided into subject bands of 100. A code names one kind of mistake: mistakes fixed in the same way share a code, and the message tells their forms apart. At the end of 0.29 the codes in `[diag.list]` are renumbered once into the new bands; codes of the same kind of mistake are merged, and retired codes are dropped. Adopted in the proposal `diagnostic-code-bands` (#837).

## 2026-11-24 (Std.Tcp, a TCP client as a platform effect)

- `[lib.layers]`, `[api.std.process]`, `[api.std.tcp]`, `[target.wasm.output]`, `[target.wasm.run]`, `[target.wasm.external]`: Adds a TCP client to the platform layer of std. The effect `Tcp` opens connections, reads and writes `Bytes` on them, and closes them. An open connection can be upgraded to TLS in place with `upgrade_tls`. The system handler `SystemTcp` uses `node:net` and `node:tls` on JS, POSIX sockets on native, and `wasi:sockets@0.3.0` on WASM, where TLS runs in a TLS component bundled with the compiler and composed into `main.wasm`. TLS on native and listening for connections are not included. ```emel import Std.Bytes import Std.Tcp.{Tcp, HostNotFound, ConnectionRefused, ConnectionClosed, TcpFailure} fn ping(host: String) -> Option[Bytes] fails HostNotFound | ConnectionRefused | ConnectionClosed | TcpFailure uses { Tcp } { tcp = use Tcp conn = tcp.connect(host, 6379) tcp.write(conn, Bytes.encode_utf8("PING\r\n")) reply = tcp.read(conn, 512) tcp.close(conn) reply } ``` Adopted in the proposal `tcp` (#563).

## 2026-11-24 (Task replaces Fiber, and the range of concurrent work is a with item)

- `[task]`, `[task.basic]`, `[task.group]`, `[task.background]`, `[task.combinators]`, `[task.interrupt]`, `[task.cause]`, `[task.parallel]`, `[task.deferred]`, `[task.semaphore]`, `[task.queue]`, `[api.std.task]`, `[api.std.exit]`, `[api.std.cause]`, `[api.std.deferred]`, `[api.std.semaphore]`, `[api.std.queue]`, `[api.std.http]`, `[api.std.process]`, `[module.resolution]`, `[kw.annotation]`, `[effect.decl]`, `[effect.handler]`, `[effect.escape]`, `[effect.async]`, `[effect.label]`, `[type.fn]`, `[type.rules]`, `[ext.call]`, `[dyn.suspend]`, `[dyn.memory]`, `[lib.layers]`, `[lib.http-service]`, `[lib.api-rules]`, `[target.js.outcome]`, `[target.js.abort]`, `[target.js.event-loop]`, `[target.wasm.output]`, `[lsp.hover]`, `[lsp.completion]`, `[lsp.code-action]`, `[glossary.context]`, `[glossary.terms]`, `[open.next]`, `[diag.list]`: - The range of concurrent work is no longer the special function `Fiber.scope`. It is an item of a with, provided by a built-in handler. - Fiber is renamed Task: `Std.Fiber` becomes `Std.Task`, `Fiber[A]` becomes `Task[A]`, and `fork` becomes `start`. - Work whose results are awaited is started in a `Task.Group`. Work whose results are not looked at is started in a `Task.Background`. - Deferred, Queue and Semaphore are no longer made by operations of Scope. Each is an item of a with of its own: the capability of a built-in effect, provided by a built-in handler of the same name. - A task gives its result only through `join`. `await` and `interrupt` are removed, and so is `Interrupt` of `CauseKind`. - In the implementation of a suspend fn, a call that may suspend cannot follow a direct call of resume (E0461). - Fiber is removed in the same version, without a period in which both exist. Adopted in the proposal `task` (#834).

## Section names of chapter 11 before Task

- The section names below were renamed or retired when Task replaced Fiber (the proposal `task`). They are kept for references from earlier history and proposals, and MUST NOT be reused.

### Concurrency (renamed) `[fiber]`

Renamed to `[task]`.

### fiber (renamed) `[fiber.basic]`

Renamed to `[task.basic]`.

### Fiber.scope (renamed) `[fiber.scope]`

Renamed to `[task.group]`.

### Combinators (renamed) `[fiber.combinators]`

Renamed to `[task.combinators]`.

### Interruption (renamed) `[fiber.interrupt]`

Renamed to `[task.interrupt]`.

### Causes of failure (renamed) `[fiber.cause]`

Renamed to `[task.cause]`.

### Parallelism (renamed) `[fiber.parallel]`

Renamed to `[task.parallel]`.

### Deferred (renamed) `[fiber.deferred]`

Renamed to `[task.deferred]`.

### Semaphore (renamed) `[fiber.semaphore]`

Renamed to `[task.semaphore]`.

### Queue (renamed) `[fiber.queue]`

Renamed to `[task.queue]`.

### Std.Fiber (renamed) `[api.std.fiber]`

Renamed to `[api.std.task]`.

### No leaking (retired) `[fiber.escape]`

Informative. Retired when Task replaced Fiber. The capabilities of chapter 11 cannot leak by the rules of `[effect.escape]`, and `Task[A]` is a capability-bound type (`[task.group]`).

## 2026-11-24 (Reading a Duration from text, and Encode, Decode and Shaped for Duration)

- `[api.prelude]`, `[lib.layers]`, `[api.std.duration]`, `[api.std.dynamic]`, `[api.std.shape]`, `[open.list]`: Add `Duration.parse(s: String) -> Duration fails ParseError`. It reads a length of time in two forms: numbers with units (`1h30m`, `1.5s`, `2h 30min`, `30 seconds`), and the time part of an ISO 8601 duration (`PT1H30M`, `-PT1.5S`). The units are the hour and shorter ones; days and weeks are not read. Add `Duration.to_iso8601`, which writes the ISO 8601 form. `to_string` keeps its form (`1500ms`), which answers `[open.list]` 48. Duration also gets Encode, Decode and Shaped: Encode writes the text of `to_string`, Decode reads text with `parse`, and the shape is a String with no note. The range (an Int64 of milliseconds) and the unit of Duration do not change. Adopted in the proposal `duration-parse` (#737).

## 2026-11-23 (Telling the entry module of the JS host with import.meta.main)

- `[target.js.module]`: `main.mjs` decides whether it is the entry module of the JS host with `import.meta.main`. Only a JS host that does not define `import.meta.main` compares the real path of `process.argv[1]` with the path of `main.mjs`, as `js-direct-entry` (#677) specified for every host. With this, importing `main.mjs` from code that the JS host evaluates (`node -e`) does not launch `main`, on every host that defines `import.meta.main`. Adopted in the proposal `js-entry-import-meta-main` (#829).

## 2026-11-23 (Running main.mjs directly)

- `[target.js.module]`, `[cmd.build]`: `main.mjs` written by `emela build` for the `js` target launches `main` when the JS host is started with it (`node target/emela/js/main.mjs`), with the same outcomes and exit codes as `emela run`. Importing `main.mjs` from another module does not launch `main`. An HTTP service is unchanged: it is started through `serve.mjs`, and its `main.mjs` does not launch anything. For a program that is not an HTTP service, `emela run` starts the JS host with `main.mjs` itself instead of a launcher passed with `-e`. Adopted in the proposal `js-direct-entry` (#677).

## 2026-11-23 (Handlers with type parameters)

- `[effect.decl]`, `[effect.with]`, `[effect.handler]`, `[effect.layer]`, `[effect.label]`, `[type.rules]`, `[grammar.decl]`, `[grammar.expr]`, `[diag.list]`, `[lsp.hover]`, `[lsp.completion]`, `[lsp.inlay-hint]`: - A handler can declare type parameters of ordinary types (`handler Memory[S](value: S): State[S]`). Set type parameters (E, R) stay out, as for effects (E0424). - Each item of a with determines the type arguments. They are inferred from the arguments of init and from what uses the effects the item provides; when they are not determined, they are written (`with InMemoryRepo[UserId, User] { ... }`). - Type parameters can have trait bounds, checked at the item. - An item of a layer writes its type arguments unless the arguments of init determine them. - Type parameters on handler members (`handler Open[T](...)` declared in an effect) are out of scope. Adopted in the proposal `generic-handler` (#817).

## 2026-11-23 (Warn about type parameters of a fn that its signature does not use)

- `[fn.decl]`, `[trait.decl]`, `[ext.decl]`, `[diag.list]`, `[lsp.code-action]`: When a type parameter of a top-level fn, a trait function or an `@external` fn does not appear in the type of the fn (its parameters, return type, fails and uses), the compiler warns (W0305), and the language server offers a quick fix that removes it. A type parameter that appears only in type annotations inside the body is warned about too, because no call can determine it. Type parameters of types, enums and handlers are out of scope. Adopted in the proposal `unused-type-parameter` (#806).

## 2026-11-23 (Capabilities are told apart in types and in R)

- `[intro.experimental]`, `[lsp.hover]`, `[ext.boundary]`, `[glossary.terms]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.escape]`, `[fiber.scope]`, `[fiber.escape]`, `[fiber.deferred]`, `[fiber.semaphore]`, `[fiber.queue]`, `[api.std.fiber]`, `[type.rules]`, `[trait.builtin]`, `[open.next]`, `[diag.list]`: This proposal follows `effect-alias` (#731) and `closure-r-by-caller` (#736), which #791 implemented for 0.29. - A capability is a handler after its init has run and before its release: an instance of a handler. Each item of a with makes one. - The x of `with x = Item` is the capability itself. Type checking tells capabilities apart, in types and in R. - Calling an operation of a capability adds that capability to R (x for `x.read()`). A capability type records a set of capabilities, so capabilities of different withs can be put in the same list. The elements of R are effects, declared labels and capabilities. - One principle: a capability cannot leave the with that made it. A value whose type or R contains the capability cannot leave the with, and type checking sees it. Whatever path a value takes, the capability stays in its type, so there are no paths to enumerate. - A capability type is still written `use E` in source. A parameter `x: use E` receives a capability that the caller passes. - A capability is not widened to its effect. - A capability is still an ordinary value. Inside the same with, it can be passed, stored, returned, put in a data structure and captured by a closure, as any other value. - Capture checking (capture sets and roots) is no longer needed. The experimental feature `capture-checking` is removed without being made stable. - Everything lands in 0.29, with #791. `use E` written as an expression (W0403 since #791) becomes a compile error in 0.30. Adopted in the proposal `capability-identity` (#732).

## 2026-11-23 (The R of a closure is provided only by its caller)

- `[effect.use]`, `[effect.with]`, `[type.rules]`, `[fiber.scope]`, `[grammar.lex]`, `[ext.boundary]`, `[diag.list]`: The R of an anonymous function or a local fn is provided only by the side that calls it; the withs that enclose the place where it is made no longer provide handlers, matching the types. Forked children use the handlers at the time `Fiber.scope` is called, without exception. The R of a callback to the host MUST NOT contain an effect. A function value `x.op` of an effect alias resolves when it is called, `(use E).M(...)` is not expanded, and `<-` is one token. Adopted in the proposal `closure-r-by-caller` (#736).

## 2026-11-23 (Reading an Instant from text, and Encode, Decode and Shaped for Instant)

- `[lib.layers]`, `[api.std.instant]`, `[api.std.dynamic]`, `[api.std.shape]`: Add `Instant.parse(s: String) -> Instant fails ParseError`. It reads a date and time with an offset from UTC, in the form that `Instant.to_string` writes and the `date-time` of RFC 3339, extended with a space between the date and the time, the offsets `±HHMM` and `±HH`, and a space before a numeric offset, so that the timestamps written by PostgreSQL and SQL Server can be read too. The offset is required. Instant also gets Encode, Decode and Shaped, written and read as the text of `Instant.to_string` and `Instant.parse`. The range (an Int64 of milliseconds) and the unit of Instant do not change. Adopted in the proposal `instant-parse` (#730).

## 2026-11-23 (Effect aliases: `x <- Effect` resolves at the call)

- `[grammar.expr]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.escape]`, `[fiber.scope]`, `[diag.list]`: - A statement `x <- Effect` is added. x is called an effect alias. x is not a value; its name is scoped lexically, and `x.op(...)` reaches the innermost handler of Effect at the time of the call and adds Effect to R. - Inside a closure or a local fn, the withs that enclose the function do not resolve it. Effect stays in the R of the closure, and the side that calls the closure provides it. - `(use E).op(...)` becomes shorthand for `{ h <- E; h.op(...) }`. A call written in place makes no root, and is checked only through R. - `use E` written as a value (`x = use E`, an argument, an element of a data structure) still works as a fixed value, and capture checking still checks it. - `use E` written as an expression is deprecated in both forms (W04xx). Making a value with `use E` and binding it to a name is replaced by `x <- E` or by a named item (`with x = H`). This proposal is the first step. The second step, `capability-identity` (#732), defines a capability as an instance of a handler, tells capabilities apart in types and in R, and makes `use E` written as an expression a compile error. Each construct is checked by exactly one mechanism. | Construct | What it is | Checked by | |---|---|---| | `x <- E`, `(use E).op(...)` | The effect, resolved at the call | R (types) | | `x = use E`, `with x = H`, `use E` written as a value | A fixed value | Capture sets | Adopted in the proposal `effect-alias` (#731).

## 2026-11-19 (Effects on the left of `.`, E0417 for handler members, and capability fields in suspension)

- `[module.resolution]`, `[effect.use]`, `[effect.handler]`, `[diag.list]`: Three more gaps in `handler-member` and `handler-member-gaps`, found while implementing them (#656). 1. An effect can be written on the left of `.`, only to name its handler members (`Files.Open`). When a module and an effect of the same name are both found, `X.M` names the handler member M of the effect if it has one, and otherwise the definition M of the module. 2. E0417 on the init and the release of an inner handler is reported once for each call that may suspend, as for an fn operation, with a fixed message and help. Opening a `suspend handler` member is a new reason for a call that may suspend. 3. Rule 4 of `handler-member-gaps` is refined. Calling an operation of a capability held in a field of a handler through `self` (`self.inner.read(max)`) in an operation body does not require its effect by name. It still counts as a call of its effect for whether the body may suspend. In release, it does not require its effect by name either; when it may suspend, Async becomes a requirement of the handler. Adopted in the proposal `handler-member-gaps-2` (#670).

## 2026-11-19 (Suspending handler members, bound layers, handler members of labels, and capability fields)

- `[effect.decl]`, `[effect.use]`, `[effect.handler]`, `[effect.with]`, `[effect.label]`, `[type.effect-bound]`, `[grammar.decl]`, `[diag.list]`: Four gaps in `handler-member`, found while implementing it (#656). 1. A handler member is declared `suspend handler` when the init or the release of its handlers may suspend. An effect with a suspend handler member is not Immediate. The init and the release of an inner handler of a handler member without `suspend` are checked as the body of an fn operation is (E0417). 2. `with x = L { ... }`, where L is a layer, is a compile error, with the same code as a handler member item written without `x =` or as an item of a layer. 3. A label of an effect has the handler members of its underlying effect. 4. Calling an operation of a capability held in a field of a handler (`self.inner.read(max)`) adds nothing to R. Adopted in the proposal `handler-member-gaps` (#667).

## 2026-11-18 (Host effects, what the host provides to a launch)

- `[effect.decl]`, `[effect.async]`, `[effect.host]`, `[effect.with]`, `[ext.call]`, `[ext.export]`, `[ext.entry]`, `[test.constraints]`, `[lib.layers]`, `[lib.http-service]`, `[api.std.platform]`, `[api.std.process]`, `[api.std.env]`, `[api.std.file-system]`, `[diag.list]`: An effect whose handler exists only in the host is called a host effect, and `Async` is one of them. Two host effects are added: `ProcessHost` (the host is a process) and `PageHost` (the host is a page of a browser). An external function whose host function runs only in a process declares `uses { ProcessHost }`, and the requirement stays in R through handlers and layers, inferred as `Async` is. The entry decides which host effects are provided, so a handler for processes used in a page is the usual E0402. `Platform` becomes a layer of only the handlers that every host has, and `Std.Process` gains a layer `Process` that also includes the handlers for processes. Also, only the compiler can declare an effect without operations, and the `uses` of an external function can only be `{}` or host effects. An image for explanation only (not for the specification): the entry decides which rootstock the program is grafted onto. The rootstock decides the environment it grows in, and the tree cannot replace it. Adopted in the proposal `host-effects` (#617).

## 2026-11-18 (A built-in trait for capability types, Capability)

- `[trait.builtin]`, `[effect.use]`, `[diag.list]`: Add a built-in trait `Capability`. Only capability types `use E` satisfy it, and users cannot implement it (it is determined automatically, as `Immediate` is). `[C: Capability]` says in a type "a capability of any effect". Adopted in the proposal `capability-trait` (#650).

## 2026-11-18 (Handlers that implement several effects)

- `[effect.handler]`, `[effect.with]`, `[effect.layer]`, `[effect.label]`, `[effect.use]`, `[type.rules]`, `[grammar.decl]`, `[grammar.type]`, `[diag.list]`: One handler can implement several effects (`handler H: ReadFile + WriteFile`). All the effects it implements share the same `self`. The type of a capability can be written `use ReadFile + WriteFile`, and a capability of a set of effects can be passed as the type of fewer of them. This stays a separate concept from layers. Adopted in the proposal `multi-effect-handler` (#625).

## 2026-11-18 (Handler members)

- `[effect.decl]`, `[effect.handler]`, `[effect.with]`, `[effect.use]`, `[type.rules]`, `[dyn.with]`, `[grammar.decl]`, `[grammar.expr]`, `[diag.list]`: An effect can declare handlers that its providers supply (handler members). A handler of the effect implements each of them with an inner handler of the same name. A user calls its init and binds the capability it provides with `with x = Files.Open("a.txt") { ... }`. A handler member can also be opened inside the init of a handler, and then lives as long as that handler. Adopted in the proposal `handler-member` (#624).

## 2026-11-18 (The type of a capability, use E)

- `[effect.use]`, `[effect.escape]`, `[effect.handler]`, `[fiber.escape]`, `[type.rules]`, `[grammar.type]`, `[diag.list]`: The type of a capability is written `use E`, and is an ordinary type. A capability value can be passed as an argument, put into a data structure and returned from a function (E0408, E0409 and E0410 are retired). The one rule that remains is the rule for closures that capture a capability: it does not leave the with that provides it. Capture checking (`capture-checking`) checks it statically. Adopted in the proposal `capability-type` (#622).

## 2026-11-18 (Absent keys in derived Encode and Decode)

- `[trait.derive]`, `[api.std.dynamic]`, `[api.std.dynamic.presence]`: In derived Encode and Decode, the type of a field decides how a missing key and null are written and read. - None of `Option[A]` leaves the key out (it is written as null now). A missing key and null are both read as None (as now). - `Std.Dynamic.Presence` gains `Presence[A]`, a type that tells the three states apart: a missing key, null and a value. It is meant for the bodies of partial updates. - The trait `Encode` gains `to_field`, and `Decode` gains `from_absent`. Both have default implementations, so the existing impls keep working. No attribute and no setting of a Pome is added. ```emel import Std.Dynamic.{Decode, Encode} import Std.Dynamic.Presence.{Absent, Null, Present, Presence} type TodoPatch(title: Option[String], due: Presence[String]) derive Encode, Decode ``` Adopted in the proposal `field-presence` (#652).

## 2026-11-18 (Values taken out of the handles of a scope)

- `[effect.escape]`, `[fiber.escape]`, `[open.next]`: A value taken out of a Fiber, Deferred, Semaphore or Queue (`Fiber.join`, `Deferred.await`, `Queue.take`, `Semaphore.with_permit`, ...) does not hold the root of the scope that made the handle, unless its type contains one of these types. Without this, the defaults of capture sets (`[effect.escape]`) report W0402 in correct programs, including `Fiber.all`, `race`, `both`, `map` and `timeout` of the standard library. Adopted in the proposal `scope-handle-values` (#645).

## 2026-11-18 (Self(...) in the init of a handler)

- `[effect.handler]`, `[grammar.expr]`, `[diag.list]`: Inside the init of a handler, its value can be constructed as `Self(...)`. It means the same as writing the handler's name, so the name is not repeated. Adopted in the proposal `handler-self-constructor` (#623).

## 2026-11-18 (Capture checking)

- `[intro.experimental]`, `[effect.escape]`, `[effect.use]`, `[fiber.escape]`, `[type.fn]`, `[type.rules]`, `[lsp.hover]`, `[diag.list]`, `[open.next]`: Infer, together with its type, the set of capabilities that a value holds (its capture set), and report a value that leaves the with that provides one of them. The R of a function gets a second kind of element: besides the name of an effect (`Db`), a capability itself (`primary`, a parameter `from`). The capture set is not written in source; the language server and the diagnostics show it. In 0.28 the inference, the display and the new elements of R always apply, and leaving a with is a warning. With the experimental feature `capture-checking` (`[intro.experimental]`) it is a compile error. A later version makes the error the default. Adopted in the proposal `capture-checking` (#621).

## 2026-11-18 (Experimental features)

- `[intro.experimental]`, `[intro.reading]`, `[module.pome]`, `[pome.manifest]`, `[cmd.build]`, `[cmd.test]`, `[lsp.project]`, `[diag.list]`: Add a category of experimental features to the specification. A Pome enables an experimental feature in the `[experimental]` table of its `Pome.toml`, and a command enables it for one run with a flag `--experimental-<name>`. Experimental features are outside the compatibility guarantees. Their rules are written where they belong, marked "Experimental". The first feature is expected to be capture checking (`capture-checking`). Adopted in the proposal `experimental-features` (#620).

## 2026-11-15 (Choosing the exit code with the return value of main)

- `[dyn.error]`, `[effect.with]`, `[diag.list]`, `[cmd.build]`, `[target.native.run]`, `[target.wasm.output]`, `[ext.export]`, `[lib.layers]`, `[api.std.process]`: Add to `Std.Process` (the module that std-process created) a value type `ExitCode` and the constants `EXIT_SUCCESS` (0) and `EXIT_FAILURE` (1). When the return type of `main` is `ExitCode` and `main` ends with a value, the program exits with that exit code. Every value from 0 to 255 can be returned. The return type of `main` is `()` or `ExitCode`; a `main` that returns any other type gets the warning W0304 (the value is thrown away and the program exits with 0, as now). An error still exits with 1, a defect with 101 and an interruption with 130. No function or effect operation that stops the process on the spot is added. ```emel import Std.Platform.{Platform} import Std.Console.{Console} import Std.Process.{EXIT_SUCCESS, ExitCode} error UsageError(message: String) fn main() -> ExitCode { with Platform { run() escape { UsageError(message:) -> { (use Console).print_error_line("usage: tool <file>: #{message}") Process.exit_code(2) } } } } fn run() -> ExitCode fails UsageError uses { Console } { (use Console).print_line("ok") EXIT_SUCCESS } ``` Adopted in the proposal `exit-code` (#567).

## 2026-11-15 (Dynamic, Shape and JSON in std, with derived Encode, Decode and Shaped)

- `[kw.annotation]`, `[grammar.decl]`, `[lib.layers]`, `[trait.derive]`, `[api.std.bytes]`, `[api.std.dynamic]`, `[api.std.dynamic.number]`, `[api.std.shape]`, `[api.std.json]`, `[diag.list]`, `[open.list]`: Move x/dynamic (`Dynamic`, a value in no particular format, and the traits `Encode` and `Decode`) and x/shape (`Shape`, the shape of a type, and the trait `Shaped`) into the value layer of std, as `Std.Dynamic` and `Std.Shape`. Move JSON parsing and writing (x/json) into std as `Std.Json`. The compiler derives `Encode`, `Decode` and `Shaped`. `Std.Bytes` gains `to_base64` and `from_base64`, which `Std.Json` uses to write bytes. This is planned for 0.28. ```emel import Std.Dynamic.{Decode, Encode} import Std.Shape.{Shaped} type TodoBody(title: String, due: Option[String]) derive Decode, Shaped type TodoView(id: String, title: String, done: Bool) derive Encode, Shaped ``` JSON Schema generation (`json_schema.emel` of x/shape) stays in x, in a new package x/json-schema. Adopted in the proposal `derive-encode-decode-shaped` (#503).

## 2026-11-15 (Semaphore and Queue)

- `[lib.layers]`, `[fiber.scope]`, `[fiber.escape]`, `[fiber.semaphore]`, `[fiber.queue]`, `[api.std.fiber]`, `[api.std.semaphore]`, `[api.std.queue]`, `[dyn.memory]`, `[diag.list]`, `[open.next]`: Two synchronization primitives are added to the effect layer of std, next to Deferred. - A Semaphore limits how many fibers run a piece of code at once. It is used only through `with_permit(s, f)`, which takes a permit, runs `f`, and gives the permit back however `f` ends. `try_with_permit` does not wait. - A Queue passes any number of values between fibers, in order, with a capacity. `offer` waits while it is full and `take` waits while it is empty. A queue can be closed: the values already in it can still be taken, and then `take` fails with `QueueClosed`. Both are made by operations of Scope, as Deferred is (`Fiber.semaphore(n)`, `Fiber.queue(n)`), and belong to that scope. Adopted in the proposal `semaphore-queue` (#515).

## 2026-11-15 (Stdout and Stderr in Std.Process, the output streams of the process)

- `[api.std.process]`, `[api.std.console]`, `[api.std.platform]`, `[lib.layers]`, `[cmd.build]`, `[target.native.run]`, `[target.wasm.external]`, `[open.list]`: Add to `Std.Process` two effects for the output streams of the process, `Stdout` and `Stderr`. Each has two operations: `print`, which writes without a line ending, and `print_line`, which writes a line ending after the text. They do not fail and are Immediate. The system handlers are `SystemStdout` and `SystemStderr`, and they are part of `Platform`. The test handlers `TestStdout` and `TestStderr` append what is written to `State[StdoutText]` and `State[StderrText]`. `Std.Console` does not change: `Console` writes lines meant for people, and `Stdout` and `Stderr` are the streams of the process. ```emel import Std.Platform.{Platform} import Std.Process.{Stdout} fn main() { with Platform { (use Stdout).print("Hello, ") (use Stdout).print_line("alice!") } } ``` Adopted in the proposal `stdout-stderr` (#566).

## 2026-11-14 (each for List, Array, Map and Set)

- `[lib.api-rules]`, `[api.list]`, `[api.std.array]`, `[api.std.map]`, `[api.std.set]`: `each(xs, f)` calls `f` on each element, in the order of the collection, for its effects, and returns `()`. It is added to List, Array, Map and Set. `[lib.api-rules]` also gains a rule for every function of the standard library that calls `f` once per element (`map`, `filter`, `fold`, `find`, ...): it calls `f` in the order of the collection, at most once per element, and not after the result is decided or `f` has failed. ```emel List.each(List.range(0, n), |i| { clock.sleep(100) console.print_line("#{n - i}") }) ``` Adopted in the proposal `each` (#514).

## 2026-11-14 (Release the compiler for Windows)

- `[target]`, `[target.native]`, `[open.list]`, `[lib.layers]`, `[api.std.path]`, `[module.name]`, `[module.pome]`, `[pome.fetch]`, `[cmd.build]`, `[cmd.test.outcome]`: From 0.28, the compiler is also released for Windows on x86_64. On Windows, every command and the JS and WASM targets are supported; the native target is not (18.1 #39 stays open). `[target]` stops using "the platforms for which the compiler is released" as the definition of the platforms that the native target supports, and states the two lists separately. Adopted in the proposal `windows-release` (#576).

## 2026-11-14 (Std.Process, the arguments and the standard input of the process)

- `[lib.layers]`, `[api.std.process]`, `[api.std.platform]`, `[cmd.build]`, `[target.native.run]`, `[target.wasm.output]`, `[target.wasm.external]`, `[cmd.test.output]`: Add a module `Std.Process` to the platform layer of std, for what belongs to the process, and put two effects in it first. `Args` reads the arguments given to the process: `get(index)` takes one by position, and `list()` returns all of them as a `List[String]`, without the name of the program. `Stdin` reads standard input: `read_line` reads one line, and `read_text` reads all the rest; both are `suspend fn`. The system handlers `SystemArgs` and `SystemStdin` are added to `Platform`. For tests, `TestStdin` reads from `State[StdinLines]`. There is no test handler for `Args`. `Console` does not change. Adopted in the proposal `std-process` (#565).

## 2026-11-14 (Local functions)

- `[fn.decl]`, `[fn.local]`, `[fn.args]`, `[fn.block]`, `[fn.loop]`, `[lex.comment]`, `[module.resolution]`, `[type.inference]`, `[type.rules]`, `[effect.use]`, `[effect.with]`, `[effect.escape]`, `[grammar.expr]`, `[diag.list]`: A block MAY contain a named function, a local function, written in the same form as a top-level fn: `fn name(x: T) -> U { ... }`. Its name is visible after the declaration and inside its own body, so it can call itself, and a tail call to itself is guaranteed not to consume stack. It captures the variables visible at the declaration, as an anonymous function does. It is not generalized, but it can use the type parameters of the enclosing function. Adopted in the proposal `local-fn` (#502).

## 2026-11-14 (The C target becomes the native target)

- `[target]`, `[target.c]`, `[target.c.output]`, `[target.c.cc]`, `[target.c.run]`, `[target.c.unsupported]`, `[target.c.event-loop]`, `[target.c.export]`, `[ext.decl]`, `[ext.host-type]`, `[ext.boundary]`, `[ext.c-host]`, `[ext.export]`, `[module.name]`, `[module.pome]`, `[lib.layers]`, `[api.std.file-system]`, `[cmd.build]`, `[cmd.doctor]`, `[cmd.test.out-dir]`, `[lsp.completion]`, `[open.list]`, `[diag.list]`: The build target `c` is renamed `native`. It still emits C, but C becomes an intermediate form: the specification promises a native executable made by the C compiler and linker of the machine that builds, and the header `emela.h` for host sources, not the emitted C files. The program links against the C library of that machine. Differences between the C libraries and headers of operating systems are resolved by compiling the C on that machine with its own headers; the compiler still does not read C headers, and Emela source has no construct that depends on the OS. The first argument of `@external` and `@export` is redefined as the language of the code that is linked with, not the build target. It stays `c` for the native target. Each target has one such language: `native` uses `c`, `js` uses `js`, and `wasm` uses `wasm`. The C compiler is named by `EMELA_CC` alone, and its flags are given by a new variable `EMELA_CC_ARGS`. `emela doctor` checks that the C compiler can compile and link a program against the C library. The build target `c` is deprecated in 0.28 and removed in 0.29. Adopted in the proposal `native-target` (#564).
- The section names below were renamed when the C target became the native target. They are kept for references from earlier history and proposals, and MUST NOT be reused.

### The C target (renamed) `[target.c]`

Renamed to `[target.native]`.

### C output (renamed) `[target.c.output]`

Renamed to `[target.native.output]`.

### Invoking the C compiler (renamed) `[target.c.cc]`

Renamed to `[target.native.cc]`.

### Running on C (renamed) `[target.c.run]`

Renamed to `[target.native.run]`.

### Constructs not supported yet on C (renamed) `[target.c.unsupported]`

Renamed to `[target.native.unsupported]`.

### C event loop (renamed) `[target.c.event-loop]`

Renamed to `[target.native.event-loop]`.

### C exported functions (renamed) `[target.c.export]`

Renamed to `[target.native.export]`.

## 2026-11-14 (The minimum version of Bun is 1.4.3)

- `[target]`, `[target.js.host]`, `[cmd.build]`: The JS target assumes Bun 1.4.3 or later, not Bun 1.3 or later. Before 1.4.3, Bun does not run the work that a `beforeExit` listener schedules as Node does, and `emela test` gives different results there. Adopted in the proposal `bun-minimum-1-4-3` (#560).

## 2026-11-14 (JS hosts are Node and Bun, chosen with EMELA_JS_HOST)

- `[target]`, `[target.js.host]`, `[cmd.build]`, `[cmd.doctor]`, `[cmd.test.out-dir]`, `[diag.list]`: `emela run` and `emela test` run the JS output with the host named by the environment variable `EMELA_JS_HOST`. Its value is a command, started in the same way as `EMELA_NODE` today. `EMELA_NODE` is deprecated and is read, with a warning, for one more minor version. The hosts that the JS target assumes become Node and Bun; Deno is no longer one of them. The version check before a run reads the version from inside the host, so that it knows Bun from Node and compares each with its own minimum. Adopted in the proposal `js-host-variable` (#504).

## 2026-11-10 (Separate microcontroller support)

- `[target]`, `[module.pome]`, `[lib.layers]`, `[cmd]`, `[cmd.build]`, `[cmd.doctor]`: Remove the embedded C backend, the `c-embedded` target, the `flash` command, the board and runtime configuration options, and the bundled `Std.Embedded.*` modules. Microcontroller support is maintained in the separate emelino repository. The native C target and the shared frontend and Flow APIs remain available.
- The retired section names below are retained for references from earlier history and proposals. They no longer define supported behavior and MUST NOT be reused.

### Embedded C target (retired) `[target.c-embedded]`

Informative. Removed on 2026-11-10 when microcontroller support moved to emelino.

### Embedded C output (retired) `[target.c-embedded.output]`

Informative. Removed on 2026-11-10 when microcontroller support moved to emelino.

### Embedded boards (retired) `[target.c-embedded.board]`

Informative. Removed on 2026-11-10 when microcontroller support moved to emelino.

### Embedded entry (retired) `[target.c-embedded.entry]`

Informative. Removed on 2026-11-10 when microcontroller support moved to emelino.

### Embedded project configuration (retired) `[target.c-embedded.project]`

Informative. Removed on 2026-11-10 when microcontroller support moved to emelino.

### Embedded runtime configuration (retired) `[target.c-embedded.config]`

Informative. Removed on 2026-11-10 when microcontroller support moved to emelino.

### Firmware flashing (retired) `[cmd.flash]`

Informative. Removed on 2026-11-10 when microcontroller support moved to emelino.

## 2026-11-10 (emela doctor)

- `[cmd]`, `[cmd.doctor]`, `[target.c-embedded.board]`: Add the command `emela doctor`. It resolves the external programs that each build target uses (node, cc, wasmtime, the tools of the embedded target) and the routes used to fetch Pomes, by the same rules as the commands that use them, and reports what is missing. Adopted in the proposal `doctor-command` (#535).

## 2026-11-09 (License of a Pome in Pome.toml)

- `[module.pome]`, `[pome.manifest]`, `[cmd.pome]`: Add `license` to `[pome]`, so that a Pome declares its license as an SPDX license expression. It can be omitted. Tools such as the indexer of pkgs.emela.dev read this value instead of guessing the license from the files of the repository. Adopted in the proposal `pome-license` (#524).

## 2026-11-07 (Move attempt and Exit to Std.Exit)

- `[fiber]`, `[fiber.cause]`, `[error.defect]`, `[lib.layers]`, `[api.std.fiber]`, `[api.std.exit]`, `[api.std.cause]`, `[target.c.unsupported]`, `[dyn.memory]`, `[target.unspecified]`: `attempt` and the enum `Exit` (`Success`, `Failure`) move from `Std.Fiber` to a new module `Std.Exit`. `Fiber.attempt(f)` becomes `Exit.attempt(f)`. `Cause` stays in `Std.Cause`, and `Fiber.await` returns the `Exit` of `Std.Exit`. The old names are removed without a deprecation period. Adopted in the proposal `std-exit` (#501).

## 2026-11-07 (Array)

- `[lib.layers]`, `[api.std.array]`, `[ext.boundary]`, `[target.js.value]`, `[target.impl-hint]`, `[diag.list]`: Add `Array[A]`, an immutable sequence of fixed length with O(1) access by position, to the value layer of std as `Std.Array`. Its representation is a flat block of elements. `set` returns a new array; on WASM and C, it updates the array in place when the argument is the last reference to it, so a loop that threads one array through `set` runs in O(1) per step there. A sequence is built as a List and turned into an Array; Array has no operation that grows an array. `Array[A]` becomes a boundary type of external functions on the JS target, where it is a JS `Array`. Adopted in the proposal `array` (#508).

## 2026-11-07 (Line continuation of error sets)

- `[lex.continuation]`: Rule 5 continues a line that starts with `|` when the previous line ends inside the error set of a fails clause. The proposal `closure-syntax` (#492) had kept `|` in rule 4, which applied only inside a signature, so that an error set could be written over several lines; the proposal `uses-clause` (#488) replaced rule 4 with a rule on `fails` and `uses` alone and dropped the signature. `|` cannot follow that rule, because a line that starts with `|` can start an anonymous function. A line that ends inside the error set of a fails clause is never a complete statement, and `fails` followed by a name is always a clause, so the previous line decides it without tracking the signature. The reading of correct programs does not change. Decided by the author while applying `uses-clause`.

## 2026-11-06 (Rename the effect clause to uses)

- `[fmt.io]`, `[fmt.space]`, `[lex.continuation]`, `[kw.contextual]`, `[glossary.terms]`, `[grammar.decl]`, `[grammar.type]`, `[type.fn]`, `[type.inference]`, `[type.rules]`, `[type.effect-bound]`, `[effect.decl]`, `[effect.use]`, `[effect.with]`, `[effect.handler]`, `[effect.async]`, `[effect.state]`, `[effect.label]`, `[error.fails]`, `[fn.decl]`, `[fn.operator]`, `[data.tuple]`, `[intro.layers]`, `[module.pub-signature]`, `[module.resolution]`, `[module.pome]`, `[trait.effects]`, `[trait.not]`, `[fiber.scope]`, `[fiber.combinators]`, `[fiber.interrupt]`, `[fiber.cause]`, `[fiber.deferred]`, `[ext.decl]`, `[ext.call]`, `[ext.boundary]`, `[ext.c-host]`, `[ext.export]`, `[lib.layers]`, `[api.prelude]`, `[api.std.state]`, `[api.std.fiber]`, `[api.std.deferred]`, `[api.std.http]`, `[target.js]`, `[target.c-embedded.entry]`, `[fmt.signature]`, `[lsp.hover]`, `[lsp.completion]`, `[lsp.code-action]`, `[lsp.inlay-hint]`, `[open.list]`, `[diag.list]`: The clause that writes the effect set R of a function signature or a function type is renamed from `use` to `uses` (`fn f() -> A fails E uses { R }`, `fn(A) -> B fails {} uses {}`). `uses` is a contextual keyword, as `fails` is, so no reserved word is added. The expression `use X`, the display of a capability type `use Logger`, and `use` inside init stay as they are. The old clause is a compile error that shows the rewrite (E0147). Because a line starting with `uses` can no longer be mistaken for a `use` expression, rule 4 of `[lex.continuation]` is decided by tokens alone and no longer only inside signatures. The canonical form of a clause always has braces (`uses { Db }`), and `emela fmt` rewrites both the old clause and the form without braces. Adopted in the proposal `uses-clause` (#488).

## 2026-11-05 (The JavaScript launcher names)

- `[target.js.module]`, `[ext.export]`, `[diag.list]`: `main.mjs` exports `main` and `$start` for the launcher in addition to the host exports. A two-argument `@export(js, "name")` that would duplicate one of them is E0438. The rule is conditional on the name being exported: `main` when the entry has a `main`, and `$start` when the entry's `main` or a host export of the `js` target may suspend. Adopted in the proposal `js-launcher-names` (#462).

## 2026-11-05 (Closure syntax for anonymous functions)

- `[fn.decl]`, `[fn.block]`, `[lex.continuation]`, `[grammar.expr]`, `[type.fn]`, `[type.inference]`, `[type.rules]`, `[fiber.combinators]`, `[fmt.wrap]`, `[fmt.closure]`, `[fmt.io]`, `[diag.list]`: An anonymous function is written `|x| e`, `|a, b| e` or `|| e`. The body is one expression and extends as far to the right as possible; a body of several statements is a block, `|x| { ... }`. The form `fn(x) { e }` is removed from expressions, and `fn` is used only for declarations and function types. Existing code is rewritten mechanically by `emela fmt`. Adopted in the proposal `closure-syntax` (#492).

## 2026-10-29 (Behavior when memory is exhausted)

- `[dyn.memory]`, `[target.unspecified]`, `[error.defect]`, `[fiber.cause]`, `[target.wasm.run]`: The specification does not say what happens when a program cannot obtain the memory it needs. This proposal leaves the result implementation-defined, including whether it is a defect (and therefore whether the releases run and whether the failure is observable at `Fiber.attempt`), what is written and the exit status. A program MUST NOT depend on any of these. A future proposal may fix them. Adopted in the proposal `memory-exhaustion` (#461).

## 2026-10-29 (A wildcard arm for escape)

- `[error.escape]`, `[type.rules]`, `[module.resolution]`, `[diag.list]`: An escape arm MAY be the wildcard `_`. It handles every error of the original expression, including the errors in opaque set variables, and removes all of them from E. It is meant for falling back to a default, doing nothing, or turning a failure into a defect. `_` cannot have a guard. A variable pattern stays a compile error, because a value of "one of E" cannot be typed (`[error.decl]`). Adopted in the proposal `escape-wildcard-arm` (#420).

## 2026-10-29 (The embedded C target)

- `[target]`, `[target.c-embedded]`, `[target.c-embedded.output]`, `[target.c-embedded.board]`, `[target.c-embedded.entry]`, `[target.c-embedded.project]`, `[target.c-embedded.config]`, `[module.pome]`, `[cmd]`, `[cmd.build]`, `[cmd.flash]`: Add the target `c-embedded`, which makes C for microcontrollers, and, with a board selected by `--board` or `[embedded].board`, a firmware image. `emela flash` writes the image of the last successful build after checking that its inputs and outputs have not changed. `[pome].targets` and `[build].target` can name `c-embedded`. The `[embedded]` table of `Pome.toml` and the runtime configuration file are added. This follows the pull request #387.

## 2026-10-28 (Remove the compare functions that Ord already gives)

- `[api.int]`, `[api.int64]`, `[api.std.duration]`, `[api.std.instant]`, `[target.number]`, `[open.list]`: `Int.compare`, `Int64.compare`, `Duration.compare` and `Instant.compare` are removed. These types satisfy Ord, and `Ord.compare` gives the same order. With method calls (`[type.rules]`), `n.compare(m)` finds both the fn of the module and the function of Ord, and is E0335. `Float.compare` stays: Float does not satisfy Ord. Adopted in the proposal `remove-compare` (#468).

## 2026-10-27 (Method calls)

- `[lex.name]`, `[data.type]`, `[type.rules]`, `[trait.call]`, `[module.resolution]`, `[api.list]`, `[api.string]`, `[api.std.http.request]`, `[api.std.http.response]`, `[api.std.http]`, `[lsp.completion]`, `[lsp.navigation]`, `[diag.list]`: `x.f(a)` can be written for `M.f(x, a)`, where M is the module that defines the type of x and f is a function of that module whose first parameter has that type at its head. The functions of a trait that the type implements can be called the same way, when the trait is visible by name. Functions are not marked. `String.join` moves to `List.join`, and the functions `Request.headers` and `Response.headers` are renamed to `header_values`. Adopted in the proposal `method-call` (#454).

## 2026-10-27 (Bytes)

- `[lib.layers]`, `[api.std.bytes]`, `[ext.boundary]`, `[target.js.value]`, `[diag.list]`: Add `Bytes`, an immutable sequence of bytes, to the value layer of std as `Std.Bytes`. It has functions to build, read, slice and join byte sequences, and to convert to and from UTF-8 text and hexadecimal. `Bytes` becomes a boundary type of external functions on the JS target, so that the platform layer can later pass binary data to and from the host. Adopted in the proposal `bytes` (#457).

## 2026-10-25 (Requests of HTTP services on WASM)

- `[lib.http-service]`, `[target.wasm.output]`: The headers that belong to the connection (`connection`, `keep-alive`, `proxy-authenticate`, `proxy-authorization`, `proxy-connection`, `transfer-encoding`, `upgrade`, `host`, `http2-settings`) are left out of a received request on every target, because hosts of `wasi:http` do not hand them over. On WASM a request without an authority has an empty authority, so `url` is `http:///<path-with-query>` under `wasmtime serve`. Decided while implementing the proposal `http-service` (#428).

## 2026-10-25 (What the hosts of HTTP services allow)

- `[lib.http-service]`: Headers of a response with different names are sent in an unspecified order, and values with the same name may be joined, because the Headers of the JS Fetch API keep no order between names. A response with a status outside 200 to 599, a body on 204, 205 or 304, or an invalid header becomes status 500 with one line `invalid response: <reason>` on standard error. On JS the `url` of a received request is normalized by the URL Standard, and may differ from WASM. A launch that ends with an interruption gives the host an error instead of status 500, because `Fiber.attempt` does not catch the interruption of the current fiber. Decided while implementing the proposal `http-service` (#428).

## 2026-10-25 (HTTP services)

- `[lib.layers]`, `[lib.http-service]`, `[api.std.http]`, `[api.std.http.request]`, `[api.std.http.response]`, `[target.js.module]`, `[target.wasm.output]`, `[target.wasm.run]`, `[target.c.unsupported]`, `[target.wasm.external]`, `[cmd.build]`, `[diag.list]`: Add `serve`, an entry adapter for HTTP services, to `Std.Http`. When an fn of the entry module has `@entry(Http.serve)`, the host calls that fn for every request it receives. On JS this is the `fetch` of the default export of `main.mjs`; on WASM it is `handle` of `wasi:http/handler@0.3.0`. `emela run` starts a server as it is. Adopted in the proposal `http-service` (#428).

## 2026-10-24 (Exported functions and entries)

- `[glossary.terms]`, `[kw.annotation]`, `[grammar.decl]`, `[ext]`, `[target.js.module]`, `[target.js.start]`, `[target.wasm.external]`, `[target.c]`, `[effect.with]`, `[module.pome]`, `[cmd.build]`, `[diag.list]`: `@export` declares a function that the host calls. It is the reverse of `@external`: it is written on a fn with a body and gives, for each target, the name the host sees. Its parameters and return value are boundary types. An `@export` fn whose first parameter is a function is an entry adapter, and is not exported by itself. Writing `@entry(adapter)` on a fn of the entry module creates an export that passes that fn to the entry adapter as its first argument. Entries at the everyday level (HTTP services and others) are made by pointing `@entry` at an entry adapter written at the foundation level. Adopted in the proposal `export` (#427).

## 2026-10-24 (Separate the output of emela test for people at a terminal and for coding agents)

- `[cmd.test.output]`, `[cmd.test.reporter]`, `[test.command]`: `emela test` displays its results with one of three reporters: `pretty` for a person reading a terminal, `plain` that keeps the current line format, and `agent` for a coding agent. `--reporter` selects one; when it is omitted, the environment decides. The layout of `pretty` is left to the implementation, not the specification. Adopted in the proposal `test-reporters` (#412).

## 2026-10-24 (Show where a test failed)

- `[cmd.test.output]`, `[cmd.test.outcome]`, `[test.assert]`: A defect from a failed assert carries the source location of the assert expression (the path, the line and the column). `emela test` shows that location in the details of the failure. Adopted in the proposal `test-failure-location` (#413).

## 2026-10-23 (The std hosts on WASM)

- `[target.wasm.output]`, `[target.wasm.external]`: `SystemConsole`, `SystemEnv`, `SystemRandom` and `SystemClock.now` reach the WASI 0.3 hosts through the runtime, and the component imports `wasi:cli/environment`, `wasi:random/random` and `wasi:clocks/system-clock` (all `@0.3.0`) only when the entry reaches the std host function that uses each. A fn written by a user that names the same WASI function is still a compile error. This follows the pull request #403.

## 2026-10-23 (The WASM output becomes a WASI 0.3 component)

- `[target.wasm.output]`, `[target.wasm.run]`, `[target.wasm.external]`, `[cmd.test.out-dir]`, `[diag.list]`, `[open.list]` #56: `main.wasm` is a WASI 0.3 component exporting `wasi:cli/run@0.3.0` and importing only `wasi:cli/stdout`, `wasi:cli/stderr` and `wasi:cli/exit` (all `@0.3.0`), instead of a `wasi_snapshot_preview1` command exporting `_start`. It runs with `wasmtime run -S p3=y` and needs wasmtime 49 or later; an older wasmtime is E0909 before the program runs. A reachable fn with `@external(wasm, ...)` is a compile error until the host's WIT can be declared, so the boundary types of the earlier core module import no longer apply, and E0427 is not used on WASM. This follows the pull request #401.

## 2026-10-22 (Arguments for handler init)

- `[effect.handler]`, `[effect.with]`, `[effect.layer]`, `[effect.label]`, `[grammar.decl]`, `[grammar.expr]`, `[type.rules]`, `[dyn.with]`: The `init` of a handler can take parameters, and a value is passed to it by writing `H(x: ...)` as an item of a with or a layer, or on the right side of `by` for a label. This revises "The handler itself takes no arguments." in `[effect.handler]`. Adopted in the proposal `handler-init-arguments` (#389).

## 2026-10-22 (Float.max with NaN)

- `[target.number]`: `Float.min` and `Float.max` choose by the total order of `Float.compare`, in which NaN is the largest value. `Float.max` therefore returns NaN when one argument is NaN, instead of not propagating NaN. This follows `[api.float]` and the implementation. Decided while reviewing divergences between the specification and the implementation.

## 2026-10-21 (The WASM target catches up)

- `[target.wasm.unsupported]`, `[target.wasm.external]`, `[open.list]` #56: The WASM target supports every construct of the language (suspension, fibers, the Float conversions, the grapheme cluster operations, the notes for release defects), and the std platform handlers work on it. The boundary of external functions written by a user stays narrower than 12.4 until the WASM output moves to the Component Model and its canonical ABI (#56). This follows the draft pull requests #289 to #304.

## 2026-10-21 (dbg of an `@external type` value)

- `[trait.builtin]`: `dbg` shows a value of an `@external type` as `<external Name>` on every target, instead of leaving it unspecified (the C and WASM targets were a defect, the JS target printed `undefined`). Decided while reviewing divergences between the specification and the implementation.

## 2026-10-21 (self of a handler without state)

- `[effect.handler]`: In the operations of a handler without state, `self` is the handler value and its type is the handler type, as in a handler with state, instead of `()`. Decided while reviewing divergences between the specification and the implementation; the implementation already behaved this way.

## 2026-10-21 (E0412 walks effects with different type arguments separately)

- `[ext.decl]`: When deciding which operation bodies are reachable for E0412, effects with different type arguments are different effects, as `[effect.decl]` already states. Calling `put` of `Store[String]` no longer makes the `put` of a handler for `Store[Int]` reachable. Decided while reviewing divergences between the specification and the implementation; the implementation already behaved this way.

## 2026-10-21 (`add --allow-external` covers only Pomes this add brings in)

- `[cmd.pome]`: `emela pome add --allow-external` allows only the Pome being added and the Pomes that this `add` newly brings into the lock. A Pome already in the lock is not allowed even if its version changes, because agreeing to give the host to the Pome being added does not extend to a Pome the project already depended on. Decided while reviewing divergences between the specification and the implementation; the implementation already behaved this way.

## 2026-10-21 (Split the specification into `spec/` and promoted the observable decisions from NOTES.md)

- Split `docs/spec/emela-0.20.md` into per-chapter files under `spec/`, and gave each section a stable name (`[effect.handler]`). Chapter and section numbers are unchanged. `spec/README.md` defines the layout and naming rules, the distinction between normative and informative text, the boundary with NOTES.md, and the change procedure. Proposals to change the specification go in `proposals/`.
- Merged the draft that had progressed outside the repository (the revisions from 2026-10-13 to 2026-10-19; from "Pome" to "Test dependencies and the test root" below). `[module.pome]` (4.7), `[effect.label]` (8.9), `[ext.c-host]` (12.6), and `[cmd.pome]` are text from this draft. Where a section changed in both, the version with the newer revision date was taken. For the test layer in `[lib.layers]`, the draft's 2026-10-19 decision (distribute the value comparison helpers, generators, and property testing through brix) was taken, and the repository text of 2026-10-18 that bundled them in std (commit b6e4d6a, which had no entry in this history) was removed.
- Promoted the observable items among the (supplemented) items in each crate's NOTES.md into the specification. The newly created sections are `[target.js]`, `[target.c]`, `[target.wasm]`, `[api]`, `[cmd.test]`, `[pome.overview]`, `[fmt]`, `[lsp]`, and the sections under them. Items were added to existing sections in the chapters `[lex]`, `[kw]`, `[module]`, `[data]`, `[fn]`, `[error]`, `[effect]`, `[type]`, `[trait]`, `[fiber]`, `[ext]`, `[test]`, `[lib]`, `[target]`, `[diag]`, `[diag.list]`, `[cmd]`, and `[open.list]`. Each NOTES.md item was replaced with one line that points to the name of a specification section.
- Split `[api]` out of `[lib.prelude]`, and moved the API list in `crates/emela-core/lib/README.md` into `[api]`.
- Moved 18.2 (points filled in during drafting) to `[history.filled]`, leaving Chapter 18 with only `[open]` (open questions).

## 2026-10-20 (Show of errors and W0303)

- 10.5: The derived Show of an error no longer gets W0303. Displaying an error that reaches main or a test (14.3) uses Show, but this is not counted as a "requirement" in type checking, so merely letting `error DbError(message: String) derive Show` reach main produced W0303.

## 2026-10-20 (Patterns in anonymous function parameters)

- 6.1, 6.3, 17.5, Appendix A: Parameters of anonymous functions can now be patterns that always match (`fn((key, value)) { ... }`, `fn(acc, _) { acc }`). Folding a list of tuples, or a property with `Gen.pair`, needed a binding line only to destructure a parameter and a name for an unused parameter. Parameters of top-level fns and the like stay names, because they also serve as the labels of named arguments. No shorthand (such as `_ + 1`) is added.

## 2026-10-20 (inspect requires Show)

- 7.1, 10.3, 10.5, 10.6, 13.2, 13.3, 14.3, 15.1, 17.3, 18.1 #22, #23: Limited displaying values to types that satisfy Show. `inspect` requires `[A: Show]`. An assert failure shows the values only when the types of both sides satisfy Show; otherwise it shows only the source text of the expressions. Only dbg does not require Show, and it shows a type that does not satisfy Show in its construction form (values inside it that satisfy Show use their implementation). Error declarations can also have derive. An error that reaches main or a test is shown with its Show if it satisfies Show, and only by its name otherwise. If the display of a type without Show were guessed from its structure, a display the author never decided on would become a string through inspect and reach the program. Generic test helpers require `[A: Show]`.

## 2026-10-20 (Map and Set)

- 15.2, 18.1 #36: Decided the API of `Std.Map` and `Std.Set`. They are ordered by key and require `K: Ord` of keys. The contents are a balanced tree in pure Emela, and comparison and display go by the contents. The display is a source form that rebuilds the value (`Map.from_list([(1, "a")])`).

## 2026-10-19 (Syntax of impl and handler, scope of derive, Hash)

- 10.2, 10.5, Appendix A: Assigned codes to duplicate impls, impls outside the owner, and the number of parameters of fns in an impl (E0330 to E0332).
- 10.3, Appendix A: For a Trait function that has Self only in its return type, it is a compile error (E0333) when Self is not determined inside the function.
- 3.3, Appendix A: Withdrew the dedicated diagnostic for `let` and `var` bindings (E0146).
- 3.2, 8.1, 8.4, 10.2, 17.3, Appendix A: The heads of impl and handler are now written with a colon (`impl User: Show`, `handler ConsoleLogger: Logger`). As in `[A: Ord]` and `trait Ord: Eq`, the colon means that the left side satisfies the right side. There were two words for implementing, `implements` and `impl ... for`, in opposite word orders; this unifies them. The contextual keywords `implements` and `for` are no longer used. The old forms get E0144 and E0145, which show the rewrite.
- 10.2: An impl for a type with type parameters writes the bounds on the type parameters in the head (`impl Map[K: Eq, V: Eq]: Eq`). The head is limited to the type name and a list of mutually distinct type parameters (E0328), which keeps one impl per pair of a type and a Trait.
- 10.5, 18.1 #3, #24: Limited deriving to Eq, Ord, and Show, with the same bound on every type parameter. Supertraits are not derived implicitly. W0303 reports unused derivings on non-`pub` types.
- 10.6: The compiler holds the implementations for basic types and tuples, and List and Option are written as impls in the core source. Comparison and display of types made only of derivings MAY be executed by a routine that walks the structure.
- 10.5, 10.6, 15.1, 15.2, 18.1 #36: Removed Hash. If Map and Set are built in key order, it has no use.
- 8.4: Stated how `use` is written inside init.
- 5.6, 15.2, 18.1 #3, #36, 18.3: Changed the version that introduces Traits and collections from 0.21 to 0.24.
- 10.1, 10.3, Appendix A: Added the rules for supertraits. The implementations of the supertraits are checked at the impl, and a bound includes its supertraits (`==` is available with `[A: Ord]`). A cycle is a compile error (E0329).
- Appendix B, Appendix A: An fn with bounded type parameters cannot be exported from the entry (E0327). Monomorphization chooses the impl, so the implementation is not determined unless the types it is called with from JS are determined.

## 2026-10-19 (Eq, Show, and the order of Float)

- 10.3, 10.5, 18.1 #22, Appendix A: `==`, ordering comparison, and interpolation on a type that does not satisfy the Trait are now a compile error (E0326). Types other than basic types, tuples, List, and Option need a derive or an impl, and nothing is derived implicitly. `==` on function values is also rejected.
- 10.6, 13.2, 14.3, 15.1: Separated the display for users (Show, interpolation) from the display for debugging (inspect). Added `inspect[A](value: A) -> String` to the Prelude and removed the Show bound from `dbg`. Assert failures and errors that reach main are printed with inspect. This lets generic test helpers print values without requiring `[A: Show]`.
- 10.6: Stated the contract of Ord (a total order, with Equal agreeing with `==`), and removed Float, which cannot keep it, from Ord. Ordering comparison on Float stays the built-in IEEE 754 operators. For a total order, pass `Float.compare` as a function. This avoids `<` giving different answers inside and outside generic code.
- 10.5, 18.1 #23: Allowed derive on opaque types as well. inspect also prints the contents of opaque types.

## 2026-10-19 (Missing methods in an impl)

- 10.2, 18.2, Appendix B: Stated the rule that every Trait method without a default implementation is implemented. An incomplete impl is a compile error (E0325), which lists all the missing methods.

## 2026-10-19 (Test dependencies and the test root)

- 4.7, Appendix A, Appendix B: Added dependencies used only by tests, `[dev-dependencies]`. They are ignored when the Pome is depended on, and the test dependencies of a dependency Pome are not fetched. This keeps a library's test helpers out of its users' builds just because they depend on the library.
  - Version selection runs once, over the graph combined with `[dependencies]`. This keeps the version that was tested and the version that is distributed the same.
  - The lock marks with `dev = true` the Pomes that can be reached only from the test dependency graph, and `build` and `run` do not fetch them.
  - Listing the same Pome in both is a compile error (E0240). Added `emela pome add --dev`.
- 4.1, 13.1, Appendix A: Added the test root `<project>/test`.
  - Modules in the test root are used only by tests and are not visible to dependents. This is a place for helper functions that take arguments and for generators. Putting `@test` on helper functions was rejected, because helpers without parameters would run as tests.
  - Only the test root can import test dependencies; importing them from the source root is a compile error (E0239). The test dependencies of a dependency Pome are not available locally, so a dependency Pome is designed to be usable without reading its test root or test functions. Tests in the same file as the implementation use only std and `[dependencies]`. A marker for using test dependencies from there (an import with `@test`) was not added, since it is not worth extra syntax.
- 13.1, 15.2: Removed the value comparison helpers, generators, and property testing (formerly `Std.Test.Assert`, `Std.Test.Gen`, and `Std.Test.Property`) from std, and decided to distribute them as the Pome `github.com/emela-lang/brix`. Tastes differ in how they are written and running programs do not need them, so they evolve separately from compiler versions. Test handlers (TestClock and others) stay in std, because the convention puts them in the same module as their effect.

## 2026-10-18 (Pome proxy and sumdb)

- 4.7, Appendix B, 18.1 #40: Changed fetching dependencies from fetching directly from Git to fetching through a proxy and verifying with a sumdb. The source of truth for identity and versions stays in Git tags; the proxy is a copy, and the sumdb is an append-only record. There is still no central registry (accounts, name registration, uploads).
  - Fixed the content hash as `h1:`. It is computed from the git tree, so it does not depend on the archive format or the working tree. A hash of `Pome.toml` alone is also recorded and is used when walking the dependency graph.
  - Made the match between the tag and `[pome].version`, the rejection of symbolic links and submodules, and a size limit conditions for ingestion.
  - An ingested version does not change even if the tag is moved. The contents first recorded become the contents of that version.
  - `@latest` skips versions that cannot be ingested (up to 5). This keeps `emela pome add` without a version usable even when the latest tag is broken. Temporary failures are not skipped.
  - Added `EMELA_POMEPROXY`, `EMELA_POMESUMDB`, and `EMELA_POMEPRIVATE`. `direct` and `EMELA_POMEPRIVATE` keep fetching without the proxy and fetching repositories that are not public.
  - Added `emela pome verify` and `emela pome publish`. `publish` is not a step required for publishing. It lets the author find ingestion errors first and compare the local contents with the sumdb record.
  - `publish` compares the public API with the previous version and warns when the version bump is insufficient (W0901). It does not enforce it. Enforcing it would make publish a gate for publishing, which does not fit the policy of keeping the truth in Git. Because fails and use appear in types, added side effects and errors are also detected as incompatible changes. During v0, the required bump shifts down by one level. An ingested version cannot be withdrawn, so `--dry-run` was added to try it before pushing.
  - A major version of v2 or above is a separate Pome with `/vN` at the end of its source path (18.1 #40). The `[dependencies]` keys, the lock, the cache, proxy URLs, and sumdb records are all keyed by source path, so two incompatible majors can coexist as they are. Separating them only by tag was rejected, because the two cannot coexist and cannot be called "separate Pomes". A tag whose major does not match `/vN` is not considered a version of that Pome. The default root name is formed by removing `/vN`.
  - Allowed multiple Pomes in one repository. On github.com, the path up to `owner/repo` is the repository and the rest is a directory. Tags of a Pome in a directory are prefixed with the directory (`platform-cloudflare/v0.1.0`). This lets each Pome in a repository bump its version separately. Other hosts are not handled for now, because the repository boundary cannot be determined from the source path.
  - Added diagnostics for builds that use dependencies: `@external` in a dependency (E0233), a `[pome].emela` that is too new (E0234) and an old minor (W0203), a root name that does not form a module name (E0235), and a dependency that cannot be used (E0236). A root name that is a reserved name is a compile error (E0203), and one that collides with the Pome's own modules or with another dependency is a compile error (E0204).
  - A dependency's `@external` can be used only when the `allow` in `[external]` of the Pome being built permits it (E0233). An `@external` fn in a dependency cannot be pub (E0237). An external function that omits use can only be used inside a handler in the first place (12.2), so the only path to the host visible to dependents is effects. `[pome].targets` declares the targets the Pome runs on (E0238). Added `emela pome add --allow-external`, and the lock lists the files that contain `@external`. Target-specific parts are confined to handlers, and the entry chooses them. There is no way to write per-target dependencies.
  - 12.1, 18.2: Files that `@external` points to are copied to the output directory and read by relative path. The output works after being moved, and rewriting such as platform-cloudflare's build.sh is no longer needed.
  - The compatibility of changes that remove fails and use is covered in 18.1 #41.

## 2026-10-17 (Effect labels)

- 3.2, 8.3, 8.9, 9.4, 17.3, 17.5, Appendix A: Added effect labels (`effect L of E [default]`). A with can take `L` and `L by P`. This lets the caller provide the same effect with a different handler at each place (issue #255). Added E0429 to E0433 and W0401.
- 2.3, 6.2, 15.3, Appendix A: Renamed "label" in the sense of named arguments to "argument name", so that it is not confused with effect labels.

## 2026-10-15 (Walk only the operations in use)

- 12.1, 15.2: In the target annotation check (E0412), the body of an operation implementation of a handler written in a with is walked only when that operation is called or used as a value in reachable code. The bodies of init and release are still always walked. This lets a layer that bundles many handlers, like `with Platform`, be used on targets where some operations are not yet implemented.

## 2026-10-15 (Asynchronous host functions in C)

- 12.2, 12.6, 15.2, 18.1 #37, Appendix A: Allowed C external functions for suspend fns, in a form that reports completion later. The C function takes an `em_task *` as its last parameter, and reports completion with `em_complete_*` and a host error with `em_complete_defect`. The runtime provides, in `emela.h`, registration with the event loop (`em_after`, `em_on_readable`, `em_on_writable`) and notification of interruption (`em_on_cancel`). Users can write them in the same form, not only the bundled std. This makes extension through external functions possible in C, as it is in JS and WASM. E0428 is retired.

## 2026-10-15 (C target)

- Chapter 1, 4.1, 4.7, 12.1 to 12.5, 15.2, Chapter 16, 18.1 #37 to #39, Appendix A, Appendix B: Added `c` as a target. It emits C and builds a native executable with cc. It is Tier 2, has the same semantics as JS and WASM, and is subject to all of the rules of Chapter 16. Decided the table that maps boundary types to C types (a String is passed as a NUL-terminated UTF-8 copy, and a String received from C is `free`d as soon as it has been copied; `@external type` is `void *`). The first version of the C target (0.21) has no callbacks and no external functions for suspend fns (E0427, E0428), and the form of asynchronous host functions was left in #37. `Pome.toml` can specify the default build target `[build].target` (E0232). Added the cc diagnostics E0907 and E0908.
- 16.5: Changed polymorphic-R functions in WASM and C to monomorphization, and to propagating defects explicitly through return values (an informative section; the conclusion of `emela-0.20-backend-survey.md`).

## 2026-10-14 (Numeric comparison functions)

- 16.1: Described the behavior of `compare`, `min`, `max`, `abs`, and `Float.is_nan` added to core ((supplemented) from the implementation of the std expansion). `Float.compare` is a total order (NaN is the largest; NaN with NaN, and ±0, are Equal), and `min` and `max` do not propagate NaN. The Trait Ord in 0.21 also uses this order.

## 2026-10-13 (Pome)

- 4.1, 4.7, 12.1, 15.2, Appendix B, 18.1 #14: Decided Pome. Carried over the skeleton of spec 0032 from 0.1x (no central registry, source paths and git tags, publishing by pushing a tag) and revised it for 0.20.
  - Changed version selection from "the largest version that satisfies the requirements" to Minimal Version Selection. Requirements are only "at least", with no range syntax, and new tags do not change a build. The lock is used not to pin the selected versions but to verify the fetched contents. A major of v2 or above is a separate Pome.
  - Modules of a dependency are visible under its root name. `src/lib.emel` is the library root, and whether `main.emel` and `lib.emel` exist decides between application and library (no setting switches it). The depending side can rename the root name. `Std` and core names cannot be root names.
  - `[pome].emela` is the minimum compiler version, and a dependency for an older minor is built with a warning. There is no mechanism to switch the language per version.
  - Dependencies are fetched with `git` into the cache, and the lock records the commit and the content hash. build fetches missing dependencies but does not rewrite the lock. Added `[replace]`, which uses a local directory as a dependency.
  - A Pome used as a dependency cannot have `@external`. The only path to the host is the platform layer of std (the opening of Chapter 12).
  - std stays bundled. It can grow, but there is a criterion for what goes in. Components that are not settled are released first in `github.com/emela-lang/x`.
  - Integration with the capability manifest (0025) of 0032 is replaced by the R of public functions (a later version). The search index (Orchard) will be redesigned, and is postponed together with Bushel and vendor.

## 2026-10-13 (The host boundary)

- Opening of Chapter 12: The only path out to the host is the platform layer of std, and `@external` is positioned as a way out. A Pome used as a dependency cannot have `@external`. Missing host features (TCP sockets, Bytes, and so on) are added on the std side. This keeps every Pome running with the same semantics on both JS and WASM.

## 2026-10-13 (Negative numbers in patterns)

- 6.5, 17.6, 18.1 #17: Allowed `-` before a numeric literal, in patterns only (0.20.1). The range check treats `-` and the number as one value. Range patterns are not provided, because exhaustiveness checking would need to handle numeric intervals. Fixed the "open" note in 2.4 and retired the provisional E0116.

## 2026-10-13 (Directories outside the source root)

- Appendix B, 18.1 #32: Passing a directory outside the source root to check, build, run, or test is now a compile error (E0208), as with fmt. Previously the whole project (src) was checked and passed, which misled people into thinking the given directory had been checked. Passing a file was already a compile error (E0208).

## 2026-10-13 (Evaluation of const)

- 5.6, 18.1 #25: Dropped the rule that limits the right-hand side of a const to expressions that can be evaluated at compile time; any pure expression can be written (the implementation already did this). Evaluation happens once, on the first reference, and the result is remembered, rather than on every reference. The defect message includes the name of the const. A self-reference during evaluation is a defect, and a cycle made only of names is a compile error. A const in a pattern is checked for exhaustiveness as its value if it is made only of literals and constructors; otherwise it is treated like an arm with a guard.

## 2026-10-13 (Make match postfix)

- 6.5, 6.6, 2.5, 9.4, 17.5, 18.1 #2: Made match postfix only (`expr match { arms }`). It matches escape in form and precedence (the weakest, left-associative), so branching on the result of a pipe also reads from left to right. There is no prefix form (two ways of writing the same thing are not offered side by side). Writing it as prefix is a compile error (E0142). There is no migration period: from 0.20.0 on, only the postfix form exists (with no alpha in between; the author's policy). Added `match` to continuation rule 1 in 2.5 (since there is no prefix form, no statement starts with `match`). The form that follows a parenthesized expression with arms and no keyword was rejected, because it is hard to tell apart from a function call and hard to search for. Prefix uses in the repository are rewritten mechanically, once, in the implementation PR.

## 2026-10-13 (Postpone collections to 0.21)

- 15.2, 4.6, 6.3, 18.1 #36: Postponed Map, Set, and Array to 0.21. In 0.20, `==` and display work through built-in runtime routines rather than Traits, so if they were written in pure Emela, comparison and display could differ even with the same contents. Writing them with intrinsics would mean rebuilding them in 0.21, so they are decided together after Traits. Decided to place them in Std (`Std.Map` and so on). Placing them in core would make `map.emel` and others reserved names, which cannot be undone later.
- 15.2: Changed the criterion for core from "modules with `@intrinsic`" to "the modules of types the compiler knows as syntax, and the Prelude". State and Fiber have intrinsics but live in Std, so the old criterion no longer worked.
- 4.6, 6.3: Rewrote the examples that used Map to use core types and List.

## 2026-10-13 (Decisions for alpha.5)

- Chapter 11: Rewrote the fiber chapter. Decided the following after discussing with the author.
  - Opening of Chapter 11: Wrote down why the foundation is intrinsic (to avoid adding to the language a means to discard continuations and a means to receive defects. The approach of OCaml 5 and Koka, writing a scheduler on the user side, was rejected, because it cannot express interruption and unwinding).
  - 11.2, 18.1 #4: There are no restrictions on the closure passed to fork. A child inherits the handlers as of the call to Fiber.scope (changed from as of fork), and the child's R is included in the scope's R (the type checker implementation (types-fiber) changed this from unification to inclusion). This uses types to prevent a with inside the scope body from ending before a child does, which would leave the child hitting a released handler. Effect-TS and ZIO inherit the environment as of fork, and make users avoid this problem by choosing a kind of fork (forkScoped and so on).
  - 11.2: Made the scope the built-in effect `Scope[E, R]` (`s = use Scope`, `s.fork(f)`). If the scope were a value, `s.fork` could not be written in the grammar of 10.3, which has no method calls, and a separate leak check would be needed. As a capability, the capability rules (8.2, 8.6) apply as they are. Fiber handles stay values (`Fiber[A]`), because their number is decided at run time and they are collected into lists. join is `Fiber.join(h)`.
  - 8.1, 17.3: Allowed operation type parameters and set type parameters only for built-in effects. Added type parameters to op_sig in 17.3. Type parameters on operations of user effects are a compile error (E0426).
  - 11.1: Fairness yields are inserted at the positions of calls that may suspend, and are counted. Programs are written assuming that a switch can happen at any call that may suspend. This is implemented in alpha.5.
  - 11.4: Added `Fiber.interrupt`, which interrupts one child.
  - 11.5: Decided `join`, `await` (Exit), and `attempt` as the ways to receive results. As in 7.1, a value of a union of errors cannot be built, so the cause is represented by `Cause[E]`, whose contents cannot be extracted; it is raised again with `Cause.raise` and then received with escape. attempt is the boundary where a defect can be turned into a value (7.5; so that one panic on a server does not stop everything). An interruption of the fiber itself is not received by attempt. join on an interrupted child is a defect.
  - 11.2: When two or more children fail, the earlier failure becomes the result, and later failures are added as notes (aligned with 14.4). Composing Causes (Sequential and Parallel in Effect-TS and ZIO) was rejected, because it makes the receiving type heavy.
  - 11.3: race takes "the first to finish (with a value or an error)". A version that takes the first success can be written on top of attempt.
  - 11.2, 11.3: To reduce how much has to be written out, added `Fiber.fork` and `Fiber.deferred` (which wrap `use Scope`), and `Fiber.both` and `Fiber.map`. There is no dedicated syntax like async let and no short syntax for functions without parameters (the policy at the opening of Chapter 11 stands).
  - 11.7, 14.6: Added Deferreds that belong to a scope (`s.deferred()`). They are the minimal component for writing race in pure Emela. They also have `poll`, which looks without waiting (to check a stop signal at each step). Added them to the places where mutable state can live.
  - 11.8, 8.6, Appendix A: Leaking scopes, handles, and Deferreds is prevented by the capability rules, E0425 (the type of the value of Fiber.scope), and run-time checks. With capture sets in 0.22, all of this becomes static, and what is a compile error in 0.20 stays a compile error in 0.22. Tabulated the coverage of 0.20 and 0.22. Added E0425 and E0426, and extended E0413 to Scope.
  - 3.5, 8.1: A built-in effect is declared in the bundled source by putting `@intrinsic` on the effect ((supplemented) by types-fiber). Putting it on an effect outside the bundled source is a compile error (E0224).
  - 2.5: Added rule 4, which continues lines starting with `fails` and `use` onto the previous line, only inside signatures (reported by platform-fs; for wrapping the long fails of FileSystem and Http). Adding it to rule 3 was rejected, because it would be ambiguous with `fails` (an identifier) and `use` (an expression) inside bodies.
  - 3.3: Removed `await` from the words reserved for the future. There is no async/await syntax (the opening of Chapter 11), so there is no reason to reserve it, and it is used for the function names `Fiber.await` and `Deferred.await` (reported by types-fiber). `async` stays reserved.
  - 11.2, 11.5, 11.8, 14.5: Reflected the (supplemented) items of the JS runtime (js-fiber-runtime): fork is not a suspension point, how the result of a scope is decided, closing the scope on a child's failure, failed children visible during release, interrupting oneself, how unwinding continues, queuing a resume from another fiber, the continuation of the operation implementation after resume, handling when the event loop is empty, and the message for a finished scope. poll is also subject to the finished-scope check (the runtime's (supplemented) item excluded it, but this aligns with the leak prohibition in 11.8).
  - 15.2: Postponed Queue, Semaphore, Schedule, and Stream to later versions. A limit on the number of fibers running concurrently comes before Http.
- 15.2: Decided FileSystem and Std.Path (text only, suspend fns, one error per kind, String paths, bundled into Platform and a defect when called in the browser, and TestFileSystem kept in State).
- 15.2, 11.3, 12.2, 16: Decided the Http client (one operation, send; requests and responses as values; text-only bodies; headers as a List; 4xx and 5xx are not failures; connection failures are merged into one; timeouts through Fiber.timeout; an AbortSignal that stops the request on interruption; TestHttp, which decides responses with a function). The JS target assumes a host that runs on a server, and the browser was dropped from the scope of 0.20 (the author's policy). The browser handling of FileSystem was also dropped.
- 8.8: TestClock runs on virtual time (the same idea as ZIO's TestClock). In the form that resumes immediately, multiple fibers do not wake in time order, and tests of Fiber.timeout and race behave differently from the real thing. TestClock now depends on Async. The mechanism that knows when no fiber can make progress lives in the runtime, and it wakes the earliest sleeper when the host's event loop becomes empty (Node's beforeExit). Emela calls it through an `@external suspend fn` that points into the runtime (a suspending intrinsic would need new paths in type checking and lowering, while an external function can remove the registration of an interrupted sleeper through an AbortSignal; (supplemented) by js-fiber-runtime). In the JS output, yields are inserted before calls that may suspend inside generators.
- 15.2: Changed the errors of FileSystem and Http to `pub error` (so that they can be imported and received with escape). From the (supplemented) items of the Http implementation (platform-http), added to the text: schemes other than http and https, empty bodies, how header names are compared, and handling of the BOM.
- Coverage: alpha.5 covers FileSystem and the Http client (15.2), and all of Chapter 11 (Scope, fork, join, await, interrupt, attempt, Exit, Cause, Deferred, all, race, yields, and leak checks).

## 2026-10-12 (Dropped the labels for higher-order functions)

- 15.3: Dropped the convention of labeling function parameters `with` and predicates `where`. Both are reserved words and cannot be parameter names, and it is not worth adding syntax that separates the external label from the internal name. Function parameters stay named `f` and are passed by position. `from` for the initial value of a fold stays. To match the names in the std migration (#189), changed the examples in the text to `SystemClock` and so on.

## 2026-10-12 (Reflected from the State implementation)

- 8.8, 18.1 #35: From the lowering of State and `State.run` (#187), added to the text that the state carries over across a suspension, and the behavior of TestConsole and TestClock. Changed the TestConsole example in 8.8 to append in the order written. Added to #35 the approximation of the key used to look up handlers.

## 2026-10-12 (Reflected from the implementation of effect type parameters)

- 8.1, 17.4, 18.1 #35, Appendix A: From type checking of effect type parameters and State (#183), added to the text: omitted type arguments and a wrong number of them, use as a set, comparing down to the type arguments in R, unification of undetermined type arguments, and generalization. Added type parameters to effect_item in 17.4. Added to #35 the approximation when the same effect appears two or more times. Added E0423 and E0424.

## 2026-10-12 (Reflected from the implementation of stateful handlers)

- 8.3, 8.4, 8.5, 8.6, 14.4, 14.5, Appendix A: Reflected from type checking of stateful handlers and layers (#178) and from the runtime that runs release (#179): an overridden handler is not initialized; the init value of a handler without fields; self inside init; record update also cannot be written outside init; the initialization order is decided from the whole of requires(H) (revising "from the dependencies of init" in 8.5); the use-after-release check applies only to stateful handlers; the form of the note for a defect in release; interruption and defects in release; and with in a continuation after the with has finished. Added E0418 to E0422.

## 2026-10-12 (Split the standard library into core and Std)

- 4.1, 15.2: Split the standard library into core, which cannot be separated from the compiler (the Prelude and modules with `@intrinsic`; short names), and std, which can be (under `Std`). core is kept small and std rich. To avoid users' file names becoming reserved names each time a std module is added, only `std.emel` and `std/` are reserved. Letting user modules hide bundled modules was rejected, because writing `http.emel` would make the bundled Http unusable.
- 15.2: In 0.20, Map and Set are handled with structural comparison and a built-in hash, and Trait bounds are added in 0.21.
- 18.1: Added #33 (the names and bundling of platform handlers; target names are not exposed to users) and #34 (the conventions of the standard library API).
- 15.3, 18.1 #34: Decided the conventions of the standard library API and created 15.3. Parameters that take functions are `with`, predicates are `where`, and the initial value of a fold is `from`. Joining two is `append`, flattening is `List.flatten` and `String.concat`, and joining with a separator is `join`. Absence is an Option, and malformed input fails with an error. Conversions are gathered in the module of the depending side, except that conversion to String is each type's `to_string`. Changed `Option.unwrap_or` to `Option.or`, and removed `String.from_int`.
- 15.2, 18.1 #33: Decided to name platform handlers `System*` (system handlers) and `Test*` (test handlers), and to place them in the same module as their effect. Target names are not exposed; one handler has an `@external` for each target. There is a layer `Std.Platform.Platform` that bundles the System handlers. `Host*` is unnatural English, `Live*` has an unclear origin, and placing short names in each module would require telling modules and effects apart when reading, so these were rejected.

## 2026-10-12 (Made a way to create Instant public)

- 15.2: Made `Instant.from_unix_milliseconds` public (#172, decided after discussing with the author). Limiting where an Instant can be created to Clock guarantees nothing, since `now` and `Instant.add` can create any point in time, and it would prevent fixing the time in tests and users writing Clock handlers. The `@internal` mechanism (E0228, E0229) stays.

## 2026-10-12 (E0417 per call)

- 8.1, 9.5, Appendix A: Changed the E0417 check from whether the R of the body of an fn operation implementation is Immediate to whether the calls in the body may suspend. For an operation call this is decided by the operation's declaration; for calls of functions and function values, by the R of the type; and a call of an `@external suspend fn` always may suspend. Because Immediate is per effect, an fn operation implementation of an effect with suspend fns (Clock) could not even call an fn operation of the same effect (`now`). The R of types, handler requirements, the sets that with removes, `R: Immediate` (E0416), and function types are unchanged. Giving R the granularity of operations (`use { Clock.now }`) was rejected, because set elements, what with removes, and handler requirements would all become per operation, which would greatly change the type and effect system (Chapter 9). Inferring from a function's body that it does not suspend was rejected, because changing the body would change the checks on the caller, which breaks the rule in 8.1 that "the suspension marker is only on operation declarations, not on function signatures" (#173, decided after discussing with the author).
- 8.1, 9.5, Appendix A: With only the per-call check, a body that calls a suspend fn operation inside the with of a handler that resumes immediately (which passed before, because the body's R was empty) becomes a compile error (E0417). So the body passes if it satisfies either of two conditions: its R is Immediate, or it contains no call that may suspend. Each condition alone guarantees that the body does not suspend, so soundness holds. A body that mixes fn operations of an outer effect with suspend fn operations inside an inner with is left unaccepted, because accepting it would require looking at the with that provides each call, which makes the rule heavy (#173, decided after discussing with the author).

## 2026-10-12 (Reflected from the lowering of suspend)

- 8.1, 9.5, Appendix A: The R of the body of an fn operation implementation is required to be Immediate (E0417). Operations that wait are declared as suspend fn on the effect side. The caller can only learn whether a call suspends from the effect declaration, and if fn operations could suspend, an operation of an Immediate effect would suspend, which breaks 9.5 and 11.1. Treating every operation as possibly suspending (Immediate would lose nearly all meaning, and it is slow) and putting handler requirements into Immediate (which cannot be decided statically in functions that do not know the handler) were rejected (#167, decided after discussing with the author).
- 14.5: Stated that a continuation that is not resumed in a context that does not suspend unwinds as an interruption at that point.
- 16.5: Added to the informative table: emitting a separate suspending copy of polymorphic-R functions (specialization), and not putting Async in the evidence table.

## 2026-10-12 (Random and Env)

- 15.2, 18.2: Added to the text the operations of Random and Env added to the bundled core (#168), the random source of the JS handler, and the handling of empty values, and added 2 items to 18.2.

## 2026-10-12 (Mutable state as the State effect)

- 8.1, 8.8, 9.5, 14.6, 15.2, 17.3, 17.5, 18.1 #21: Decided to represent mutable state with the effect State[S], which has a type parameter, and `State.run`. Allowed type parameters on effects (ordinary types only), and effects with different type arguments are distinct. Handlers implement them for concrete types. There is no Ref. It was compared with a Ref closed inside a handler, requiring a built-in effect for Ref operations, swapping handler values, and having no mutable state at all; this option was chosen because it keeps the principle of passing side effects through effects (1.1) while letting reading test state and local mutable computation be written with the same mechanism.
- 9.5: Replaced the Ref.update example with an example of a callback passed to an external function.

## 2026-10-12 (Reflected from the JS runtime for suspend)

- 14.5, 12.2, 13.4: From the JS runtime for suspend (#159), added to the text: the order of execution after an immediate resume, the point a later resume returns to, handling when an operation body fails before and after resume, resume after finishing, non-Promise values and rejections, and reporting a test that ended while suspended.

## 2026-10-12 (Cross-checking the (supplemented) items in NOTES.md)

- 8.3, Appendix A: Changed `emela run` on an entry without main from the implementation's behavior, which did nothing and exited with code 0, to a compile error (E0230). This avoids nothing happening without anyone noticing.

Cross-checked the 559 (supplemented) items in the NOTES.md files of the crates against the specification, and added to the text those that affect semantics but were missing from it. Items that were only in 18.2 and not in the text were also added to the text here.

- Fixed contradictions: `_` and variables in escape arms in 4.6 (aligned with 7.3 and E0320), named arguments in 6.2 (operations on capability values can also be called with them), polymorphism in 6.3 (a const is also generalized), the type of escape in 9.4 (the arm type when the original expression is Never), file specification in 12.1 (`../` can also be used), and the display examples in Appendix A (replaced with the implementation's form).
- Added to the text: 2.2, 2.3, 2.4, 3.5 (`@internal`), 4.1, 4.6, 5.3, 5.6, 6.1, 6.5, 6.6, 7.3, 7.5 (example defect messages), 8.2, 8.3, 8.4, 9.2, 9.3 (inference groups and how types are displayed), 9.4, 9.5, 10.5, 10.6, 12.1, 12.4, 12.5, 13.2, 14.3, 15.1, 15.2 (Instant, Duration, Console), 16.1, 16.2, 17.1, 17.2, 17.3.
- Created 13.4 (`emela test`) and Appendix B (commands).
- 18.1: Added #22 to #32. 18.3: Added the range that the implementation does not yet handle.
- Appendix A: Widened the scope of E0106, and added E0138 to E0141, E0228, and E0229.

## 2026-10-12 (Reflected from type checking of suspend and Async)

- Appendix A: Added E0322 to E0324 and E0413 to E0416, and widened the scope of E0221 and E0407 (#156, #160).
- 9.2, 17.4: Sets can be written as type arguments of named types (`Handler[NotFound | Timeout, { Db, Log }]`). The syntax matches the fails clause and the use clause, and type checking verifies which type parameters accept sets (#160).

## 2026-10-12 (Decisions for alpha.4)

- 8.4, 14.4, 18.1 #9: The E of release is required to be empty, and decided how defects inside release are handled. suspend inside release is allowed.
- 8.4: init and release can be written even for handlers without fields. A handler value can be created only inside that handler's init.
- 8.5: Changed the rule so that requirements not satisfied inside a layer are not a compile error and remain in the R of the with. This aligns with the with rules in 8.3 and allows layers that take some requirements from outside.
- 8.6: Until capture sets arrive, using a released handler is a defect at run time.
- 14.5: release also runs when unwinding while still suspended.
- 18.1: Added #21 (the definition of mutable state).
- Coverage: alpha.4 covers fields, init, release, self, layer, the run-time check for use after release, and mutable state (once #21 is decided).

## 2026-10-12 (External files of the bundled core)

- 12.1, 18.2: Allowed `@external` that points to files from the bundled core sources (#155). The files are bundled with the compiler and written out to the output directory of the build.

## 2026-10-12 (Decisions for alpha.3)

- 8.7: Decided to determine syntactically whether resume may be called later, by whether the operation body uses resume in any way other than calling it directly, and if so, to add Async to the handler's requirements. Giving the type of resume an Async marker was rejected, because it would need nearly the same mechanism as capture sets (8.6, 0.22).
- 14.5: When the continuation of main ends while still suspended, `interrupted` is printed and the exit code is 130. In a test, that test fails.
- Coverage: alpha.3 covers suspend, Async, `@external suspend fn`, Immediate, Clock, and fails and use with set type parameters in declarations. Stateful handlers and layers were moved to alpha.4, and fibers (Chapter 11) to alpha.5. Interruption runs release (11.4), so stateful handlers are needed first.

## 2026-10-12 (Reflected from the implementation of effect lowering)

- 8.3, 12.1, 12.5: From the lowering of effects and external functions (#152), added to the text: what `use` inside an anonymous function refers to, handling of external functions that slipped past the check, and the message for exceptions from external functions.
- 18.2: Added 5 items supplemented by the implementation (1 from #150, 4 from #152).
- Appendix A: Added E0412.

## 2026-10-12 (Mixing within effect sets)

- 8.1, Appendix A: Decided that effect operations cannot have a use clause (E0137). Requirements of operation implementations are satisfied as handler requirements at the with. If a use clause could be written there, implementation details would leak into the effect declaration, and callers would need Db even with a test handler that does not use Db.
- 8.3, 17.4: An effect set can mix effects and set type parameters (`use { Logger, R }`). with removes nothing from hidden effect sets, so writing out the effects to be provided removes them exactly. This aligns with `fails Timeout | E` for errors (18.1 #19).
- 8.3: The example used the same name Quiet for a handler and an effect; changed it to the effect Logger and the handler ConsoleLogger (8.4). The same name is a duplicate in name resolution.

## 2026-10-12 (Reflected from the implementation of the effect set R and error lowering)

- 8.2, 8.3, 8.4, 9.3, 12.2, 14.3: From R in type inference (#147) and error lowering (#148), added to the text: the R and E of operation calls, the scope of the restrictions on capability values, with and hidden effect sets, requirements within the same with, the checks on handlers, deciding the restriction on external functions by reference, and the display of unhandled errors.
- 7.3, 9.4, 18.1 #20: Decided that a tag is removed from E only when the escape arms receive every value of that error. A value that does not match arms that receive only some values propagates as an error, not as a defect.
- 18.2: Added 10 items supplemented by the implementation.
- Appendix A: Added E0401 to E0411.

## 2026-10-12 (Reflected from the implementation of the error set E)

- 7.2, 7.3, 7.4, 9.4, 9.6: From the implementation of E in type inference (#144 to #146), added to the text: the range of set variables that escape does not remove, `-> T` and the errors of function parameters, and inclusion (subtyping) on E.
- 18.2: Added 9 items supplemented by the implementation (8 from emela-types, 1 from emela-core).
- Appendix A: Added E0318 to E0321 and W0302.
- 12.1: Decided that an fn without an `@external` for the target is a compile error only when it is reachable from the entry. The check runs in build, run, and test, and not in check or the LSP. This allows target-specific handlers (JsConsole) in the bundled core.
- 4.1, 15.2: Adding Console and JsConsole to the bundled core makes `console.emel` and `js_console.emel` directly under the source root reserved names (E0203). This follows the current rule that reserves core module names, and breaking existing programs that have files with these names is accepted.

## 2026-10-12 (escape and set variables)

- 7.3, 7.4, 9.4, 17.4, 18.1 #19: Decided that when the E that escape targets contains a set variable, escape removes nothing from the set variable. The tags to be received are removed exactly by writing them out, as in `fails Timeout | E`. For this, error_set was widened to mix tags and set type parameters. Keeping the difference symbolically was rejected because the rules get complex, and forbidding escape on set variables was rejected as too strict.

## 2026-10-08 (Reflected from the implementation)

Decided revisions:

- 17.6, 6.5: In list patterns, allow an unnamed rest `[x, ..]`. This aligns with `User(name:, ..)` for constructors and avoids naming an unused rest. The examples of missing patterns that exhaustiveness checking shows (`[_, ..]`) can also be written as source as they are.
- 17.5, 2.4, 9.4, 14.1: A list literal can end with `..expr`, once (`[x, y, ..rest]`). There was no construction syntax paired with the pattern `[x, ..rest]`.
- 18.1: Added #17 (negative numbers in patterns) and #18 (the Unicode version for graphemes).
- 4.1, 18.1 #14: A project is now determined by whether `Pome.toml` exists. Searching for an ancestor `src` from the input path string gave different results for absolute and relative paths, and even collected another project under `~/src`. The name follows the Pome of the 0.1x series (spec 0032). The format of its contents remains open.
- 2.3, 5.7, 17.3, 17.4: Type parameters can also be written as type names (`Item`). A type parameter hides an outer type of the same name, and the linter warns about it. This is the first item sorted in 18.2.
- 18.2: Added the "Verdict" column. Sorted items 1 to 21 (from the original draft), 6.1, and others.
- 18.2: Added 3 items supplemented by the built-in functions (#122).

## 2026-10-09 (Sorting 18.2)

- Decided all 41 items in 18.2. 2.3 (type parameters) and 5.5 (adding the type parenthesis `(T)`) were decided with changes. Items already implemented were decided as implemented. Decided items had the (supplemented) mark removed from the text.
- 14.3: Decided the details: an error that reaches main prints `error: ...` and exits with code 1.
- 9.2, 18.1 #7: Decided, per position, the meaning of omitting clauses in function types.
- 8.2, 18.1 #5: Decided that capability values have no type that can be written and cannot be passed as arguments. To make code use a specific handler, pass a closure.
- 7.1, 7.2, 18.1 #6: An error declaration defines a type of the same name, so error values can be treated as ordinary values.
- 4.6: Added the name resolution rules (from the name resolution implementation).
- 3.5, 15.2: Made the Prelude and core bundled `.emel` sources, with built-in functions declared by `@intrinsic`.
- 4.1, 4.6, Appendix A: Made core module names reserved names, and added E0222 to E0225 (from the continued name resolution implementation).
- 14.3: Decided that the return value of main is not printed. Output is done with `dbg`.
- 6.2, Appendix A: Stated that function values cannot be called with named arguments, and added E0304 to E0307 (from the type inference implementation).
- 13.1, Appendix A: Test functions can be referenced only from inside test functions. Added E0227.
- Appendix A: Added the type inference codes E0308 to E0317. Added to 2.4, as (supplemented), that the minimum Int cannot be written as a literal.
- 14.5, 18.1 #1: Decided that a second resume is checked at run time and is a defect.
- 2.4, 6.6, 16.2, 17.2, 18.1 #11: There is no character type, and bit operations are functions. Added `0x` and `0b` literals, seven escapes, and `"""` multi-line strings.
- 5.3, 14.1, 17.5, 9.4, 18.1 #10: Added record update in the form `User(name: "b", ..user)`. The type arguments can change.
- 2.4: Decided the type of integer literals. In type inference, a literal is a type variable constrained to "Int or Int64", and it becomes Int if it is still undetermined at the end.
- Appendix A: Added the system and the list of diagnostic codes. Messages are in English, and the display is close to rustc's. The syntax codes E0110 to E0126 were assigned in the parser.
- 18.2: Added 3 items supplemented in the parser (line breaks inside the braces of effect sets, interpolation in patterns, and parentheses in types and patterns).

Added (supplemented) items: the items in 18.2 whose "Source" is not the draft. The corresponding places in the text were marked (supplemented).

## 2026-10-07

- First version.

## Points filled in during drafting (formerly 18.2) `[history.filled]`

To the 21 items of the original draft, 50 items supplemented by the implementation (the `NOTES.md` of each 0.20 crate) were added. For the latter, "Source" names the place in the implementation. "Verdict" is one of: Open (not yet reviewed), Decided, Decided with changes (decided with different content), Sent back, or On hold. Decided items have the (supplemented) mark removed from the text.

| Section | What was filled in | Reason | Source | Verdict |
|---|---|---|---|---|
| 2.3 | Included type parameters (A, R) in the class of uppercase names | Since "a type name contains a lowercase letter" was decided, a single-letter type parameter would belong to no class | Draft | Decided with changes: can be written as either an uppercase name or a type name, and hides an outer type (2.3) |
| 2.4 | An integer literal becomes Int64 depending on context | How to write Int64 literals was undecided | Draft | Decided |
| 4.1 | File names are snake_case and are converted to PascalCase | The mapping of multi-word module names was undecided | Draft | Decided |
| 4.2 | import goes at the top of the file | There was no rule on its position | Draft | Decided |
| 5.4 | A single variant declaration cannot mix unnamed and named fields | Mixing was allowed at the call site, but the declaration side was not decided | Draft | Decided |
| 6.1 | Top-level fns write the types of their parameters | All examples are typed, but whether it is required was not decided | Draft | Decided |
| 6.3 | Binding patterns are limited to those that always succeed | The meaning on failure was undecided | Draft | Decided |
| 6.6 | Operator precedence. escape is weaker than the pipe | The precedence table was not decided | Draft | Decided |
| 8.1 | Effect operations can have fails | How to declare an operation that can fail was undecided. Aligned with the Trait rules | Draft | Decided |
| 9.3 | When a use clause is written, exactly that set is enforced | Aligned with the rules of the fails clause | Draft | Decided |
| 10.3 | Multiple bounds are joined with + | The syntax was undecided | Draft | Decided |
| 10.5 | Combining derive with a handwritten impl is a compile error | Derived from the rule that there is one implementation | Draft | Decided |
| 11.4 | release is not interrupted while it runs | Stopping in the middle of cleanup leaks resources | Draft | Decided |
| 12.3 | Host types are declared with @external type | How to write them after switching to the annotation form was not decided | Draft | Decided |
| 13.2 | assert can be used outside test functions | There was no rule on where it can be used | Draft | Decided |
| 14.1 | Evaluation is left to right. Named arguments are evaluated in the order written | The evaluation order was not decided | Draft | Decided |
| 14.2 | If init fails, only the handlers already initialized are released | Failure in the middle of initialization was not decided | Draft | Decided |
| 14.3 | An error that reaches main is abnormal termination | The handling of main's E was undecided | Draft | Decided |
| 14.5 | A continuation discarded without resume being called unwinds as an interruption | The meaning of a handler that does not resume was undecided | Draft | Decided |
| 16.1, 16.2 | Integer division truncates toward zero. Float division by zero follows IEEE. byte_size is the number of UTF-8 bytes | Results need rules to agree across both targets | Draft | Decided |
| 17.4 | Multiple effects are enclosed in braces, as in `use { A, B }` | How to annotate multiple effects was undecided | Draft | Decided |
| 2.1 | Whitespace is spaces and tabs. `\r\n` is one line break, and a lone `\r` is an unrecognized character | There was no definition of line breaks and whitespace | emela-syntax | Decided |
| 2.3, 17.2 | Names are ASCII only. Uppercase letters in the middle of lowercase names and consecutive uppercase letters in type names are lexically allowed, and the conventions are checked by the linter | The EBNF and the table disagreed | emela-syntax | Decided |
| 2.4, 17.2 | Strings cannot span line breaks. A letter right after a number is a lexical error. How `1..2` and `1.x` are read | There were no rules for the boundaries of strings and numbers | emela-syntax | Decided |
| 2.5 | `else`, `->`, and `|` at the start of a line continue the previous line. Comment-only lines and blank lines are skipped. The innermost bracket decides. Line breaks inside interpolation continue | Following the rules as written, `}⏎else` and the like become separate statements | emela-syntax | Decided |
| 4.1 | Checking converted names, digits after `_`, duplicates (including differences only in case), ignoring files that start with `.` and files other than `.emel`, and reserving `prelude.emel` directly under the root. The range of modules in single-file mode, entries outside the source root, the output directory, and paths in diagnostics | There were no rules for the details of conversion and discovery | emela-resolve, emela-driver | Decided |
| 6.3 | Bindings inside blocks are not generalized | The scope of let-polymorphism was undecided | emela-types | Decided |
| 6.5 | An arm with a guard does not cover the arms below it. Warnings for redundant arms, and display of examples of missing patterns. Omitting fields without `..` is a compile error. escape arms do not require exhaustiveness | The details of exhaustiveness checking were undecided | emela-types | Decided |
| 6.8, 16.3 | The definition of tail position (including the right side of `&&` / `||`; excluding the target of escape, the body of with, and the inside of anonymous functions) | There was no definition of tail position | emela-core | Decided |
| 7.5 | `emela run` prints a top-level defect as `defect: <message>` and exits with code 101 | How a defect looks at the boundary was undecided | emela-driver | Decided |
| 9.4 | Never becomes another type only at the joins of branches and at the top level of expected-type positions | The scope of the subtype-like treatment of Never was undecided | emela-types | Decided (implemented) |
| 10.6 | Show for basic types (Bool, Float, Int64), Ord (String in code point order), and Eq for Float | Results of interpolation and comparison need to agree across both targets | emela-codegen-js | Decided (implemented) |
| 16.1 | The remainder has the sign of the dividend. `%` on Float is fmod. Dividing the minimum value by -1 wraps around | There were no rules for integer and floating-point remainders | emela-codegen-js | Decided (implemented) |
| 17.1, 17.4 | Line breaks inside the braces of an effect set `use { ... }` are not terminators | 17.1 removes line breaks only inside `(` and `[`, so an effect set could not be split over multiple lines | emela-syntax | Decided (implemented) |
| 6.5, 17.6 | String literals in patterns cannot contain interpolation (E0117) | Interpolation is not constant, so it cannot be used for matching | emela-syntax | Decided (implemented) |
| 5.5, 17.4, 17.6 | Types and patterns have no parenthesized grouping form (`(Int)`, `(a)`). These are compile errors as one-element tuples (E0112). `(a)` in expressions is just parentheses | The grammars in 17.4 and 17.6 have no parenthesized form, and the statement in 5.5 that "`(x)` is just parentheses" reads as a statement about expressions | emela-syntax | Decided with changes: add the parenthesized grouping form `(T)` to types only. `(a)` in patterns stays a compile error |
| 10.5, 17.3 | `derive` that follows the line break right after a type or enum declaration continues the declaration | The example in 10.5 (`derive` on the next line) cannot be read under the rules of 17.3 and 2.5 | emela-syntax | Decided (implemented) |
| 17.3 | The constraint that requires `@external` on an fn without a body does not apply to trait fns | trait fns can omit default implementations (10.1), so the scope of the constraint is made clear | emela-syntax | Decided (implemented) |
| 16.1 | Converting a Float to an Int is a defect if the result is out of range or is NaN or ±Infinity (the same as the trap of WASM's `i32.trunc_f64_s`). `Float.round` rounds 0.5 away from zero. `Int64.to_int` wraps around to the low 32 bits | There were no rules for numeric conversion | emela-codegen-js (#122) | Decided (implemented) |
| 16.2 | `String.split(s, "")` splits into graphemes. Substring matching works on sequences of code points. The whitespace of `String.trim` is the 25 characters of Unicode White_Space (U+FEFF is not included) | There were no rules for string operations | emela-codegen-js (#122) | Decided (implemented) |
| 10.6 | Interpolation outputs only a top-level String as it is. A String inside a list or a constructor is enclosed in `"..."` and escaped | There were no rules for display in interpolation and dbg | emela-codegen-js (#122) | Decided (implemented) |
| 4.1 | In single-file mode, only the files reachable by import from the entry are read and checked | This keeps errors in unrelated sibling files out of the diagnostics | emela-driver | Decided (implemented) |
| 4.6 | Namespaces and tie-breaking by position, import and re-export, constructor collisions, hiding the Prelude, types of built-in modules, and where self is visible | There were no name resolution rules | emela-resolve | Decided (implemented) |
| 7.3, 9.4 | The "opaque set variables" that escape does not remove are set type parameters, hidden set variables, type parameters of a single error type, and set variables being generalized. From set variables being inferred in the same group, tags are removed exactly | The range of "set variable" in 18.1 #19 was undecided | emela-types (#145) | Decided (implemented) |
| 7.4, 9.2 | The E of an fn with a written return type is the union of the fails clause and the hidden set variables in positive positions in the parameter types. Passing a function that fails to a hidden set variable in a negative position is a compile error (E0321) | `-> T` means "no errors", but errors of function parameters propagate (9.2), so the relation between the two was undecided | emela-types (#145) | Decided (implemented) |
| 9.4, 9.6 | The E of function types is not unified but becomes an inclusion constraint (subtyping on E only). The direction is reversed in parameters, equal in type arguments of named types, and the same in list and tuple elements | Whether a function with a smaller E can be placed in an expected-type position was undecided | emela-types (#145) | Decided (implemented) |
| 9.2 | Omitting fails in a function type in the type annotation of a lambda parameter gives an inference set variable (since lambdas are not generalized) | Lambda parameters are "inside parameter types", but they cannot become hidden set type parameters | emela-types (#145) | Decided (implemented) |
| 9.3 | When a definition without a return type is generalized, a set variable in a negative position with no upper or lower bounds becomes a set type parameter. Other set variables take the least solution. Inclusion into a parameter of `fails E1 \| E2` is approximated by leaning on the first variable | The rules for generalizing set variables were undecided | emela-types (#145) | Decided (implemented) |
| 7.2 | If the type of e in `fail e` is a type variable, it is a single error type. A type that is not an error is a compile error (E0319) | fail on a value whose type is undetermined was undecided | emela-types (#145) | Decided (implemented) |
| 7.3 | escape arms are limited to error constructors (E0320). An arm for an error that the original expression cannot raise gets W0302 (only when E has no opaque set). An escape with an error in it is treated as receiving everything | The constraints on arm patterns and the handling of useless arms were undecided | emela-types (#145) | Decided (implemented) |
| 9.3 | Display omits an empty E, except inside the parameters of function types, where `fails {}` is shown. Hidden set variables are shown as `E(f)`, `E(f, 2)` | How E appears in the LSP and in diagnostics was undecided | emela-types, emela-lsp (#145, #146) | Decided (implemented) |
| 15.2 | Console has two operations, `print_line` and `print_error_line` (each adds a newline; no fails). The effect is in module `Console`, and the JS handler's module and handler are both `JsConsole` (`WasiConsole` for WASI). Later changed to `SystemConsole` in `Std.Console` (18.1 #33, #189) | The individual names in the platform layer were not decided | emela-core (#143) | Decided (implemented) |
| 8.2 | Calling an operation on a capability value puts the effect in R and the operation's fails in E. Capability value types unify only with the same effect, and are displayed as `use Logger` | The R of operation calls and the type of closures that capture capabilities were undecided | emela-types (#147) | Decided (implemented) |
| 8.2 | The restriction on capability values looks only at the top-level type of a value. Parameters are E0408, data structures E0409, and return values E0410. Values in the body of a with are not checked (8.6 is 0.22) | The scope of the "cannot pass, store, or return" check was undecided | emela-types (#147) | Decided (implemented) |
| 8.3, 14.2 | with removes only tags, and removes nothing from hidden effect sets. A handler of another effect in the same with can satisfy requirements, and a cycle is a compile error (E0411) | The treatment of R corresponding to escape (18.1 #19) and requirements within the same with were undecided | emela-types (#147) | Decided (implemented) |
| 8.3, 13.3, 5.6 | main is the `main` of the entry module. main and test functions have an empty R even if they have a use clause. The R of the value of a const is also empty (E0402) | The definition of main and the handling of a main with a use clause were undecided | emela-types, emela-driver (#147) | Decided (implemented) |
| 8.4 | A handler implements every operation exactly once (E0404, E0405) with the matching number of parameters (E0406), and the E of an operation body is included in the declared fails (E0318) | The details of handler checking were undecided | emela-types (#147) | Decided (implemented) |
| 9.3 | An fn without a use clause has its R inferred even if its return type is written (with no polymorphic recursion within a group). The R of an fn with a use clause is the union of the written set and the hidden effect sets in positive positions of its parameters | How "R is always inferred" in 9.3 combines with the rules in 7.4 was undecided | emela-types (#147) | Decided (implemented) |
| 9.3 | R is displayed as is if it has one element, as `{ A, B }` if it has two or more, and as `{}` if empty. In parameter positions, `use {}` is shown. Hidden effect sets are shown as `R(f)`, and generalized ones as `R`, `R1` | How R appears in the LSP and in diagnostics was undecided | emela-types (#147) | Decided (implemented) |
| 9.3, 17.4 | Effect sets are displayed not in the order written but with effects first and set type parameters after | The display order of mixed sets was undecided | emela-types (#150) | Decided (implemented) |
| 8.3 | `use X` inside an anonymous function first looks at the enclosing withs (within the same top-level function), and if there are none, refers to what the caller of the anonymous function passed | Whether "the same function" includes anonymous functions was undecided | emela-core (#152) | Decided (implemented) |
| 12.1 | An `@external` that points to a file is read after conversion to an absolute path from the directory of the source that contains the declaration (the output depends on the location of the source). An external function without a target annotation that was output although it is not reachable is a defect if called | The resolution of file specifications and the handling of external functions that slipped past the check were undecided | emela-core, emela-codegen-js (#152) | Decided with changes (2026-10-18): JS copies files other than `.emel` under the source root to the output directory and reads them by relative path (12.1). This keeps the output working after it is moved, and keeps the location of dependency files (the cache) out of the output |
| 12.5 | The defect message for an exception from an external function is prefixed with the exception's name, as in `TypeError: bad`. A value that is not an Error gives `uncaught exception: ...`. An external function that returns `()` discards the host's return value | The details of exceptions and return values at the boundary were undecided | emela-codegen-js (#152) | Decided (implemented) |
| 12.1, Appendix A | Placed E0412, the target check, in E04xx (external functions are the same side-effect path as effects; E05xx to E08xx are reserved) | The code band for external function diagnostics was undecided | emela-driver (#152) | Decided (implemented) |
| 12.1 | The `.mjs` files that the bundled core points to are embedded in the compiler, and only when used, all of them are written to `emela_core/` in the output directory, in the same layout as `lib/`. The specifier is rewritten to `./emela_core/x.mjs` | Bundled sources have no path on disk and cannot read the files next to them | emela-core, emela-driver (#155) | Decided (implemented) |
| 15.2 | Random has two operations, `int()` and `float()` (`bytes` from 0.1x is not included, because there is no Bytes). JsRandom draws with `crypto.getRandomValues` (later changed to `SystemRandom`; #189). Values in a range and seeded pseudo-random numbers are provided separately | The individual names in the platform layer were not decided | emela-core (#168) | Decided (implemented) |
| 15.2, 12.4 | Env has only `get(name) -> Option[String]`. Option cannot cross the boundary, so the host functions of JsEnv are split into `has` and `get`, and the result is assembled inside the handler. An empty value is `Some("")`. `random.emel`, `js_random.emel`, `env.emel`, and `js_env.emel` are reserved names (later no longer reserved, after std moved under `Std`; 4.1, #189) | The individual names in the platform layer were not decided | emela-core (#168) | Decided (implemented) |
| 12.2 | The restriction on external functions that omit use is decided by reference (they cannot be taken out as values). Anonymous functions inside an operation body count as inside. The host side effects of external functions are not put in R | The range of "where they can be called" and the R of external functions were undecided | emela-types (#147) | Decided (implemented) |
| 13.3, 14.3 | Errors that reach main or a test are displayed the same way as dbg (a String with quotes). An error with fields of function type shows only its name | The display of unhandled errors was undecided | emela-codegen-js (#148) | Decided (implemented) |
| 16.3 | Self tail calls that can fail are also turned into loops. The inside of escape (both the target and the arms) is not traversed | The handling of tail calls of functions that can fail was undecided | emela-core (#148) | Decided (implemented) |
| 10.2 | Every Trait method without a default implementation is implemented, and the missing ones are all listed with E0325 | The handling of incomplete impls was not stated | emela-driver | Decided (implemented) |
| 4.7 | The format of `Pome.lock`. TOML with `version = 1` and an array of `[[pome]]` tables (`path`, `version`, `commit`, `hash`, `manifest`, and the optional `external` and `dev`). It lists the whole dependency graph, sorted by source path | 4.7 decided only the fields to write, and the format and scope (whether transitive dependencies are included) were undecided | emela-pome | Open |
| 4.7 | If the major of `[pome].version` or of a version in `[dependencies]` does not match the `/vN` of the source path, it is an error in `Pome.toml` | This makes the rule that a mismatched tag is not a version an error earlier, at the file stage | emela-pome | Open |
