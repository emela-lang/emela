# 12. External functions `[ext]`

A host function is declared as a fn with `@external` and no body. One with side effects adds two effects to R: the External of its module, which only the handlers of that module remove (`[effect.external]`), and the host effect `Io`, which only the entry provides (`[effect.host-access]`). This way, every side effect goes through a named effect, and a function that reaches the host says so in its type.

`@external` is a last resort. The way out to the host is the job of the effects in the platform layer of std (15.2). Libraries and applications are written on top of them in pure Emela, so that they run with the same meaning on both JS and WASM. The `@external` functions of a Pome used as a dependency can be used only when the Pome being built allows them in `[external]`, and the dependency shows them to the outside as effects ("Pomes that touch the host" in 4.7). Host features that most programs use are added to std as platform effects or as value types (Socket, Bytes, and so on). A feature that only a particular host has (Cloudflare Workers, for example) goes in a target-specific Pome.

## 12.1 Declaration `[ext.decl]`

```emel
@external(js, "console.log")
fn console_log(msg: String) -> ()

@external(js, "Math.sin")
@external(wasm, "env", "sin")
@external(c, "sin")
pure fn sin(x: Float) -> Float

@external(js, "./http_ffi.mjs", "fetchText")
@external(wasm, "wasi:http/client", "fetch")
suspend fn fetch_text(url: String) -> String
```

- The parameter types and the return type are always written. The compiler cannot see inside the function, so it does not infer them.
- Experimental (`default-arguments`). A parameter can have a default value (`[fn.args]`). The call passes it, so the host function receives every argument.
- `pure` before `fn` declares that the external function has no host side effects: it reads and changes nothing outside the program, and its result depends only on its arguments (`[ext.call]`). Such a function is called a pure fn. `pure` is written only on an external function that is not a `suspend fn`. Written on an fn with a body, on an fn without `@external`, or together with `suspend`, it is a compile error (E5005). A pure fn has no uses clause (E5002).
- Until the minor version after the one that adds `Io` (`[effect.host-access]`), `uses {}` written on an external function that is not a `suspend fn` declares a pure fn, and is reported with the warning W5001. From that version, it is a compile error (E5002). The formatter rewrites it as `pure fn` (`[fmt.signature]`).
- A type parameter of an `@external` fn follows the rule of `[fn.decl]` for type parameters that do not appear in the type (W3002). Type parameters do not exist at run time, so one that does not appear in the type distinguishes nothing on the host side either. Where an `@external` fn is referred to, the type given to each type parameter that appears in its type MUST be a boundary type (`[ext.boundary]`); otherwise it is a compile error at the reference (E5006). The check is made after the types of the definition that contains the reference are inferred. A type parameter of that definition is not a boundary type, whether it is written (`fn keep[A](x: A) { stash(x) }`) or made by generalization (`const STASH = stash`, `[type.inference]`), and neither is `Self` in a trait: each can stand for a type that is not a boundary type where the definition is referred to, and that reference is not checked again. A type variable that is still undetermined after that inference, and is not generalized to a type parameter of the definition, is not a boundary type either (`fn f() { stash(make_any()) }`, where `make_any[A]() -> A` is an `@external` fn): no type is chosen for it, and a type annotation determines it.
- An `@external` fn MAY be pub. Where another module refers to it, it has the External of the module that declares it, not of the referring module (`[effect.external]`), so one that adds External is called only inside the handlers of its module. Other modules reach the host through those handlers, or through an effect and a handler that the module declares for them. A pure fn can be called directly by other modules when it is pub.
- One `@external` is written per language. A fn MAY have annotations for several languages. Two annotations for the same language on the same fn is a compile error (E1302).
- The arguments of `@external` on a fn have the form `(language, "name")` or `(language, "file", "name")` only (E1301). The language names the language of the code that is linked with: `js`, `wasm` or `c` (E1303). The strings cannot contain interpolation.
- Each build target uses one language. An annotation takes effect when its language is the language of the build target.

  | Build target | Language |
  |---|---|
  | `js` | `js` |
  | `wasm` | `wasm` |
  | `native` | `c` |

- If the first argument of `@external` on a fn is not a name, the remaining arguments of that annotation are not checked. An annotation whose arguments could not be parsed (one with a syntax error) is not checked for the form of `@external`.
- An unknown language name gives only E1303 and is not counted as a duplicate of the same language (E1302). For a duplicate, E1302 is reported on the language name of the second and later annotations.
- The strings of `@external` MAY be multiline strings.
- A fn with no annotation for the language of the build target is a compile error (E5001) only when it is reachable from the entry point (main and the exported fns, 12.7, for `emela build` and `emela run`; the test functions for `emela test`). When a handler is written in a with, the fns called from the bodies of its init and release become reachable. A fn called from an operation body becomes reachable only when that operation is called or used as a value somewhere in reachable code (an effect with type parameters is called only through capabilities, `[effect.decl]`: calling `put` through a capability of `Store[String]` does not make the `put` of a handler for `Store[Int]` reachable). Unreachable fns are not checked, so a fn with only a JS `@external` is not a compile error in a WASM build as long as it is not reachable. Writing `with Platform()` still builds for a target that has no annotation for Http, as long as Http is not used.
- In a library-only project (4.1), the external functions reachable from public functions are checked instead of those reachable from an entry point.
- This check runs in build, run and test. `emela check` and the LSP do not choose a target, so they do not run this check.
- An external function that is emitted without being reachable (copied out of a public fn) and has no annotation for the language of the build target is a defect when called.
- A file (`"./http_ffi.mjs"`) is referred to by a path relative to the directory of the source that contains the declaration (starting with `./` or `../`). The JS output copies the non-`.emel` files under the source root of the Pome that holds the referred file into the output directory, and reads them there by relative path (in single-file mode, only the referred files are copied). They are placed under `emela_project/` for the project, `emela_tests/` for the test root during testing (13.4), `emela_pomes/<source path>@<version>/` for dependencies, and `emela_core/` for the bundled core, in the same layout as under the source root. The output still works when the whole output directory is moved elsewhere. A file MAY read other files of the same Pome by relative path.
- For `c`, `(c, "name")` refers to a C function resolved at link time (one from the C library or another library of the OS). It is for C functions whose prototype is made of the C types of 12.4 only. A C function whose use needs a structure, a macro or a constant of the C library is called through a C source that converts them to boundary types. `(c, "file", "name")` refers to a C source (`.c`) by a path relative to the directory of the source that contains the declaration, and the compiler compiles that file together with the output and links it (`[target.native.cc]`). The `.c` files that the bundled std refers to are bundled with the compiler together with std.
- The prototype of a C function is determined from the types of the Emela declaration by the table in 12.4. The compiler does not read C headers. The behavior when the types of the declaration and the host function do not match is unspecified.
- A call is written the same way as a call to an ordinary function.

## 12.2 What a call adds to R `[ext.call]`

| Declaration | Meaning | What a call adds to R |
|---|---|---|
| `pure fn` | Has no host side effects (`[ext.decl]`) | Nothing |
| `fn` with `uses` omitted | Has host side effects | `Io` (`[effect.host-access]`) and the External of its module (`[effect.external]`) |
| `fn` with host kinds in `uses` (`uses { ProcessHost }`) | Has host side effects, and works only on that kind of host (`[effect.host-kind]`) | `Io`, the External of its module, and those host kinds |
| `suspend fn` | Needs to wait for completion | Async, `Io`, the External of its module (even with `uses {}`), and the host kinds in its uses |

- The compiler cannot verify that a pure fn has no host side effects. The person who declares it is responsible for it.
- Every external function, except a pure fn, has in its type `Io` and the External of the module that declares it (`[effect.external]`). Neither is written in its uses clause.
- An external function can be called and referred to anywhere. What it requires is in R: External, which only the bodies of the handlers of the module remove, and the host effects Async and `Io` and the host kinds, which only the entry provides. A function value that refers to it can be carried wherever its type allows, and called only where its R is provided, so only inside the handlers of the module when it adds External (`[effect.external]`), and only where `Io` is allowed (`[effect.host-access]`).
- A pure fn adds nothing, and can be called anywhere.
- An external function declared as `suspend fn` adds External, `Io` and Async even when `uses {}` is written.
- A call of an external function declared as `suspend fn` is three exchanges with the host: the runtime asks the host to start an operation, asks it to cancel the operation when the waiting task is interrupted, and is told by the host that the operation is done, with its result. The calling task waits until then. Their form is in `[target.js.abort]` for JS and in 12.6 for C.
- A host that drops an operation without telling that it is done makes global exhaustion (`[dyn.suspend]`).
- The uses clause of an external function contains only host kinds (`[effect.host-kind]`), or nothing. Anything else, including Async, `Io`, another effect and a set type parameter, is a compile error (E5002). Suspension is declared with `suspend fn`, not with Async, and host side effects by leaving out `pure`, not with `Io`. A pure fn has no uses clause, not even an empty one (E5002).

## 12.3 Host types `[ext.host-type]`

```emel
@external
type Connection
```

An `@external type` is an opaque type that represents a host object. It has no fields (`[kw.annotation]`), and the annotation takes no arguments. Emela can only pass its values around.

- Writing an argument list on the annotation of an `@external type` is E1301, even an empty `()`. Two `@external` without arguments on the same type give no diagnostic.
- An `@external type` cannot have a `uses` clause (E5007): the host makes its values, so they do not record a capability (`[type.rules]`). A capability-bound type is therefore never a boundary type (`[ext.boundary]`). To bind a resource of the host to a capability, wrap the host type in a capability-bound type. With `opaque`, other modules cannot take the host value out of it (E2105):

  ```emel
  @external
  type RawHandle

  pub opaque type Handle(raw: RawHandle) uses Files
  ```

- On the native target, a value of an `@external type` is a host pointer (`void *`). Emela neither frees nor inspects this value. Resources are freed from the release of a handler, by calling an external function that frees them (14.6).

## 12.4 Boundary types `[ext.boundary]`

Only values of the following types cross the boundary between the program and the host. The type of each parameter and the return type of an external function MUST be a boundary type; otherwise the declaration is a compile error (E5006). In the declaration, a type parameter of the external function counts as a boundary type, since the type given to it is checked where the function is referred to (`[ext.decl]`).

- Int, Int64, UInt8, UInt, UInt64, Float, Bool, String, Bytes (`Std.Bytes`), `()`
- `Array[A]` (`Std.Array`), where `A` is a boundary type (so `Array[Array[Int]]` and `Array[Bytes]` are boundary types)
- Types declared with `@external type`, whatever their type arguments are (a value of one is a host object, and holds no value of its type arguments that the program can take out without an external function)

No other type is a boundary type: not a List, a tuple, a user-defined type, a capability type (`use E`) or a function type, whatever it contains. Such a value is converted to boundary types inside a handler.

- A function of the program is not given to the host, and the host does not give one of its functions to the program.
  - To take what happens on the host, the program waits for it with an `@external suspend fn` (`[ext.call]`), and calls its own functions for it. Such a call takes only what happens while it waits: what happens while the program is not waiting is kept by the code on the host side (in a queue, for example) and given to the next call, or it is lost.
  - To use a function of the host, the program holds it as a value of a host type (`[ext.host-type]`), and calls it through an external function.
  - An answer that the host needs while it delivers an event, before the program can run, is written on the host side.
- An external function that returns `()` discards the host's return value and returns `()`.
- A Bytes received from the host is copied when it crosses the boundary, so a later change to the host's buffer does not change the Bytes, and the Bytes does not keep the rest of a larger host buffer alive. A Bytes passed to the host MUST NOT be modified by the host; if it is, the behavior is unspecified. Whether the runtime passes its own buffer or a copy is implementation-defined.
- An Array received from the host is copied when it crosses the boundary, and each element is converted as a value of type `A` received from the host would be (a String element is normalized as in 12.5, and a nested Array is copied by this rule). A later change to the host's array does not change the Array. An Array passed to the host MUST NOT be modified by the host; if it is, the behavior is unspecified. Whether the runtime passes its own array or a copy is implementation-defined.

For the language `c`, the types map to C types by the following table.

| Emela type | C parameter | C return value |
|---|---|---|
| Int | `int32_t` | `int32_t` |
| Int64 | `int64_t` | `int64_t` |
| UInt8 | `uint8_t` | `uint8_t` |
| UInt | `uint32_t` | `uint32_t` |
| UInt64 | `uint64_t` | `uint64_t` |
| Float | `double` | `double` |
| Bool | `bool` (C99 `_Bool`) | `bool` |
| String | `const char *` (NUL-terminated UTF-8) | `char *` (NUL-terminated, allocated with `malloc`) |
| `()` | Not a parameter | `void` |
| Bytes | `const uint8_t *data, size_t len` (two parameters) | `em_bytes` |
| `@external type` | `void *` | `void *` |

- A host function MUST be defined with external linkage. The emitted C declares host functions with the prototypes this table determines. Parameters are in the order of the declaration, and a function with no parameters takes `(void)` (`void host(void)`).
- The emitted C includes only the runtime header, so a host function whose name is the same as a declaration in a standard C header does not cause conflicting declarations.
- A String is passed to C as a pointer to its NUL-terminated UTF-8 bytes. The memory is owned by the runtime: the host MUST NOT modify or free it, and the pointer is valid until the host function returns, and for an external function declared as `suspend fn`, until the task completes (12.6). A task that is canceled still completes, so the pointer is valid until that completion. If the C side uses the string after that, it copies the string. Whether the runtime passes its own bytes or a copy is implementation-defined.
- When the string contains U+0000, it is a defect before the call (a C string cannot represent it). In this case the host function is not called, and the message is `a string passed to C contains U+0000`.
- A String received from C is copied into an Emela string, and freed with `free` right after the copy. Sequences that are not valid UTF-8 are replaced with the replacement character (U+FFFD) (the same idea as the normalization in 12.5). The replacement is one replacement character per maximal subpart of an invalid sequence. A returned NULL is a defect. The message is ``external function `f` returned NULL`` (`f` is the name of the external function).
- A Bytes parameter takes two C parameters in its position: a pointer to its first byte and the number of bytes. For the empty Bytes, `len` is 0 and `data` MAY be NULL. The bytes are owned by the runtime: the host MUST NOT modify or free them. They are valid for as long as the pointer of a String parameter is (above). Whether the runtime passes its own bytes or a copy is implementation-defined.
- A Bytes is returned as `em_bytes`, a struct declared in `emela.h` (12.6), which a `.c` file whose host function returns Bytes includes:

  ```c
  typedef struct em_bytes {
    uint8_t *data;
    size_t len;
  } em_bytes;
  ```

- A returned `em_bytes` is copied into a Bytes, and `data` is freed with `free` right after the copy. `data` is allocated with `malloc`, or is NULL when `len` is 0. A NULL `data` with a `len` greater than 0 is a defect, with the message ``external function `f` returned NULL``. A `len` greater than 2^31 - 1, the largest size of a Bytes, is a defect, with the message ``external function `f` returned more bytes than a Bytes can hold``; the runtime frees `data` in this case too.
- A C type not in the table, such as `int` or `uint16_t`, is converted to a type in the table by a small function written on the C side. The compiler does not guess the width of integers.
- The native target does not support Array at the boundary yet. When the build target is `native` and an external function reachable from the entry, or an exported fn, takes or returns a type that contains an Array (`Array[Bytes]` included), it is a compile error (E5204). The C form of an Array is not decided yet (18.1 #58).

## 12.5 Exceptions and failures `[ext.exception]`

- An exception thrown by an external function is a defect. The message is the exception prefixed with its name (`defect: TypeError: bad`), and a value that is not an Error gives `uncaught exception: ...`.
- An exception thrown by host code outside a call of an external function (for example in a timer callback after the call returned) is also a defect, with the same message. It ends the launch as a defect (`emela run` exits with 101, and a test ends as a defect).
- `fails` cannot be written on the declaration of an external function. A result to be treated as a failure is returned as a value by the host side and turned into a fail inside a handler.
- When a string received from JS contains an unpaired surrogate, it is normalized to the replacement character at the boundary.
- C has no exceptions. A failure of a C function is returned as a value by the host side and turned into a fail inside a handler (`errno` is not mapped to a failure automatically).
- When a C function calls `abort` or is stopped by a signal, the process ends instead of a defect. The exit code is 128 + the signal number, as in Appendix B.

## 12.6 Asynchronous host functions in C `[ext.c-host]`

A C function cannot return a value that completes later, so an external function declared as `suspend fn` on the native target is written so that it reports completion to the runtime later. The runtime provides the following types and functions in the header `emela.h`, which it writes to the output directory. The `.c` file of an external function includes it.

```c
#include "emela.h"

static void on_timer(em_task *task, void *ctx) {
  em_complete_unit(task);
}

// @external(c, "./clock.c", "host_sleep")
// suspend fn host_sleep(ms: Int) -> ()
void host_sleep(int32_t ms, em_task *task) {
  em_after(ms, task, on_timer, NULL);
}
```

- The C function of an external function declared as `suspend fn` takes `em_task *task` after the parameters from the table in 12.4, and returns `void`. `task` represents the fiber waiting for completion.
- `em_task` is an incomplete type, and the host handles only `em_task *`. `em_callback` is the type of a function that the runtime calls back, `void (*)(em_task *task, void *ctx)`.
- Completion is reported with the function that matches the return type: `em_complete_int`, `em_complete_int64`, `em_complete_float`, `em_complete_bool`, `em_complete_string` (takes NUL-terminated UTF-8 allocated with `malloc`; the runtime copies it and then calls `free`), `em_complete_bytes` (takes `uint8_t *data, size_t len`, with `data` allocated with `malloc` or NULL when `len` is 0; the runtime copies the bytes and then calls `free`), `em_complete_unit` and `em_complete_handle` (`@external type`).
- A function that returns UInt8, UInt or UInt64 completes with `em_complete_uint8` (takes `uint8_t`), `em_complete_uint` (takes `uint32_t`) or `em_complete_uint64` (takes `uint64_t`).
- Invalid sequences and NULL in the value passed to `em_complete_string` are treated the same as the return value of an external function that returns String (12.4). NULL and the length passed to `em_complete_bytes` are treated the same as the return value of an external function that returns Bytes (12.4).
- When a task is completed with a completion function that does not match the return type (completing a function that returns String with `em_complete_int`, for example), the waiting fiber receives a defect (``external function `f` was completed with `em_complete_int`, which does not match its return type``). The function that matches a function returning `()` is `em_complete_unit`.
- A mistake on the host side is reported with `em_complete_defect(task, message)`. It is a defect in the waiting fiber (12.5). A result to be treated as a failure is returned as a value and turned into a fail inside a handler.
- The `message` of `em_complete_defect` is copied and used as the defect message as it is, with no prefix. A NULL `message` gives an empty message.
- A completion function is called exactly once for each `task`. It MAY be called right away inside the C function (the task completes on the spot and the fiber does not suspend), and it MAY be called later. A second call is a defect.
- When the task completes on the spot (inside the C function), the fiber does not suspend and continues with that value. Otherwise, the fiber suspends until completion and resumes on completion (12.2).
- The message of the defect for a second completion is ``the task of external function `f` was completed twice``. If the second completion happens on the spot (inside the same C function), it is a defect of that call. If it happens later (in a callback or on another thread), the launch (main or a test) ends with that defect. For a second completion after the runtime has reused the record of the task for another task, the name of the external function is not known, so the message is `the task of an external function was completed twice`.
- `em_task *` is a handle, not the address of storage the host can read. The host MUST NOT read what it points to. From the call of the external function until completion, the handle MAY be passed to any function in `emela.h`. After completion, it MAY be passed only to a completion function, and that is the defect for a second completion. The runtime recognizes handles even after it frees the task, so a second completion does not touch freed storage.
- The same handle is given to another task again only after the same record has been used for the next 2^32 tasks (2^12 tasks in an environment with 32-bit pointers). A completion that late can complete another task.
- Passing a pointer not received from the runtime to a function in `emela.h` is a host mistake. The runtime prints `emela: <function> was given <pointer>, which is not a task` to standard error and aborts.
- The completion functions can be called from any thread. The runtime wakes the event loop and resumes the waiting fiber. The other `em_` functions can be called only from the runtime's thread (inside an external function and inside a callback the runtime calls).
- Completions from other threads reach the fibers on the runtime's thread in the order they arrive. Copying a String and receiving an `@external type` value happen on the runtime's thread.
- When an `em_` function that is not a completion function is called outside the runtime's thread, the runtime prints `emela: <function> was called outside the runtime's thread` to standard error and aborts.
- As functions that register waits in the event loop, the runtime provides `em_after(ms, task, callback, ctx)` (after a number of milliseconds), and `em_on_readable(fd, task, callback, ctx)` and `em_on_writable(fd, task, callback, ctx)` (when a file descriptor is ready). The callback is called on the runtime's thread and usually calls a completion function inside it.
- A callback is called with `(task, ctx)` as arguments. A negative `ms` for `em_after` counts as 0. The deadlines and order of timers are in `[target.native.event-loop]`.
- A file descriptor registration fires only once. When the descriptor is ready, the runtime removes the registration and then calls the callback. To wait again, register again.
- Completing a task removes the timers and file descriptors registered for that task, and their callbacks are no longer called. Passing a completed task to `em_after`, `em_on_readable`, `em_on_writable` or `em_on_cancel` does nothing.
- When the waiting fiber is interrupted (`[task.interrupt]`), the callback registered with `em_on_cancel(task, callback, ctx)` is called (notification of cancellation, 12.2). Even after the interruption, the C side calls a completion function exactly once (the value is discarded). This frees the storage of `task`.
- The runtime also cancels a task and calls its `em_on_cancel` callback when the launch ends, and when the waiting fiber gets the defect of global exhaustion (`[dyn.suspend]`).
- Calling `em_on_cancel` again on the same task replaces the previous callback. Calling `em_on_cancel` before completion on a task that has already been canceled calls the callback on the spot.
- The bundled `sleep` completes right away inside its cancellation callback. This also removes the timer.
- Registrations left after the launch ends are discarded. Tasks that have not completed are not freed (another thread can complete them later, and that completion discards its value).
- A host function that hands a task to another thread MUST keep the event loop waiting with its own registration (an `em_after` with a long deadline, for example). Tasks held by other threads alone do not keep the launch from being considered stalled (`[target.native.event-loop]`). The registration is removed on completion.
- A host that has an event loop of its own MAY run it on the runtime's thread. It enters the loop inside a callback registered with `em_after`, `em_on_readable` or `em_on_writable`, and leaves it to return from the callback. In between, it uses `bool em_run_ready(void)` and `size_t em_waits(em_wait *to, size_t cap, int64_t *ms)`. What they do to the event loop is in `[target.native.event-loop]`.
- `em_run_ready` does, without waiting, what is ready. It MAY return when there is more to do. It returns true when the launch goes on. When it returns false, the host MUST leave its loop. Outside of a launch, and after the launch has ended, it does nothing and returns false.
- During a launch, `em_run_ready` is called only by a callback registered with `em_after`, `em_on_readable` or `em_on_writable`. When it is called while Emela code runs (inside an external function or a callback of `em_on_cancel`), the runtime prints `emela: em_run_ready was called while Emela code is running` to standard error and aborts.
- A callback that `em_run_ready` calls MAY enter a loop of its own and call `em_run_ready` there. The whole launch goes on in the inner loop. When the launch ends there, `em_run_ready` returns false in each of the loops.
- `em_waits` writes what the event loop waits for to `to`, at most `cap` elements, and returns how many there are. An `em_wait` is a struct of `int fd` and `bool writes`: a file descriptor that is waited for until it can be written to when `writes` is true, and until it can be read otherwise. The first one becomes readable when another thread completes a task, and the host MUST NOT read from it. `*ms` becomes 0 while there is work waiting for a non-blocking iteration, and the host calls `em_run_ready` again without waiting. Otherwise it becomes the number of milliseconds until the earliest timer: 0 when its deadline has passed, and -1 when there is no timer. The result holds until the next call of a function in `emela.h` or until Emela code runs.
- `em_waits` is called only where `em_run_ready` is. Outside of a launch, and after the launch has ended, it writes no element, `*ms` becomes -1, and it returns 0. When it is called during a launch while Emela code runs, the runtime prints `emela: em_waits was called while Emela code is running` to standard error and aborts.
- The types and the function signatures of `emela.h` can change between versions, like any other API.

## 12.7 Exported functions `[ext.export]`

```emel
@export(c, "TIM2_IRQHandler")
pub fn on_tick() -> () { ... }

@export(js, "default", "add")
pub fn add(a: Int, b: Int) -> Int { a + b }
```

- `@export` is written on a top-level fn with a body. Writing it on any other declaration, or on a fn without a body, is E1301. Its arguments have the form `(language, "name")` or `(language, "interface", "name")`, as for `@external` (12.1). A fn MAY have several `@export` for the same language. Malformed arguments are E1301, and an unknown language is E1303. An `@export` takes effect when its language is the language of the build target.
- An `@export` fn exposes itself to the host under each name. Each call by the host is one launch, as main is.
- The parameters and the return value of an `@export` fn are boundary types (12.4) (E5101). Its E MUST be empty and its R MUST be empty except for the host effects Async and `Io` (E4301). An exported fn is called by a host of a kind the program does not know, so it is given no host kind (`[effect.host]`).
- Experimental (`default-arguments`). The host passes every argument. A default value (`[fn.args]`) has no effect on a call from the host.
- A function type is not a boundary type (`[ext.boundary]`), so an `@export` fn that is not an entry adapter has none in its parameters or in its return value (E5101). The host does not pass a function to the program, and the program does not return one to the host.
- An `@export` fn that is not an entry adapter is allowed only in the entry module (E5102).
- Two exports with the same name for the same language, from `@export`, `@entry` or the launcher of `main.mjs` (`[target.js.module]`), are a compile error (E5103).
- How each target exposes the fn is in `[target.js.module]`, `[target.native.export]` and `[target.wasm.external]`.

## 12.8 Entry adapters `[ext.entry]`

- An `@export` fn whose first parameter has a function type is an entry adapter. An entry adapter is not exposed by itself, and MAY be in any module. Its first parameter need not be a boundary type; the other parameters and the return value are boundary types (E5101).
- `@entry(T)` is written on a top-level fn `f` of the entry module. Writing it outside the entry module is E5102. Its one argument is a lower name (`serve`, a fn of the same module) or a `qualified` path (`Http.serve`) that names an entry adapter; anything else is E5104. `f` MUST be accepted as the first argument of `T` (E5105).
- For each `@export` of `T`, the program exposes under the same name a fn that takes the remaining parameters of `T` and returns `T(f, ...)`. Each call is one launch.
- `f` remains an ordinary fn. It can be called, including from tests.
- The function type of the first parameter of an entry adapter MAY have one host kind in its uses (`[effect.host-kind]`), and the R of the adapter MAY contain it. The host provides it for each launch through the adapter.
