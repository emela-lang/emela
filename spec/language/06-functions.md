# 6. Functions and expressions `[fn]`

There is one form of call, `name(arguments)`, and functions and constructors follow the same rules. Every syntactic element is an expression, except the statements: a binding, an effect alias (`x <- E`, `[effect.use]`) and a local fn (`[fn.local]`).

Experimental (`ensure`). An ensure statement (`[fn.ensure]`) is a statement too.

## 6.1 Function declarations `[fn.decl]`

```emel
fn add(x: Int, y: Int) -> Int {
  x + y
}

fn map[A, B](xs: List[A], f: fn(A) -> B) -> List[B] { ... }

pub fn find(id: Int) -> User fails NotFound uses { Users } { ... }
```

- In a top-level fn and a local fn (6.9), the parameter types are written (omitting them is a compile error (E3006)). In a loop expression (6.8) they are not written; they are inferred. In an anonymous function they can be omitted. In an fn in an impl or a handler they can be omitted as well, since the declaration of the trait or the effect gives them (10.2, 8.4; experimental `dyn-handler`: and in the implementation of a `dyn handler` member, `[effect.dyn-handler]`). The return type, `fails`, and `uses` can be omitted. The meaning when they are omitted is defined in 7.4 and 9.3.
- A call determines the type parameters of a top-level fn only from the type of the fn: the parameter types, the return type, the fails clause and the uses clause, including inside function types and in the type arguments of named types. When the return type, the fails clause or the uses clause is omitted, the inferred one is used (in `fn f[A](x: Int) { none: Option[A] = None; none }` the return type is inferred as `Option[A]`, so A appears in it). A type parameter that does not appear in the type of the fn is never determined, so the compiler warns (W3002) at that type parameter in the list. A bound (`[A: Show]`) and type annotations inside the body do not count as appearing. Ordinary type parameters and set type parameters are treated alike.
- The body is a block, and the value of the last expression is the return value. There is no `return`.
- An anonymous function is written `|x| x + 1`. The parameters are written between `|` and `|`, separated by `,` (`|acc, x| acc + x`). An anonymous function without parameters is written with the token `||` (`|| fetch(1)`). Parameter types can be omitted. There is no annotation of the return type.
- The body is one expression and extends as far to the right as possible: it includes `|>`, binary operators, and postfix `match` and `escape`. It ends where an expression ends: at a `,` or a closing bracket, at the end of a statement, and at the end of an arm. A body of several statements is a block, `|x| { ... }`. A `{` after the parameter list always starts a block, because records and constructors are written with parentheses (5.1).
- Since the body takes everything to its right, an anonymous function that is called, piped, or used as the left operand of an operator is enclosed in parentheses (`(|x| x + 1)(2)`).
- `fn` is written only in declarations, local fns (6.9) and function types. `fn(...)` in an expression is a compile error (E1405).
- A parameter of an anonymous function, and of an fn in an impl or a handler (10.2, 8.4; experimental `dyn-handler`: and of the implementation of a `dyn handler` member, `[effect.dyn-handler]`), can be a pattern instead of a name (`|(key, value)| ...`, `|acc, _| acc`, `|Request(url:, ..)| url`). A type, when written, comes after the pattern (`|(a, b): (Int, Int)| a + b`).
  - A parameter pattern is limited, as for bindings, to patterns that always match (6.3, E3108).
  - `|p| body` means the same as `|t| { p = t; body }`, and `fn f(p) body` in an impl or a handler the same as `fn f(t) { p = t; body }` (experimental `dyn-handler`: and `dyn handler M(p) body`, implementing a member, the same as `dyn handler M(t) { p = t; body }`). Parameters are matched from left to right. Binding the same name in two parameters is a compile error (E2109).
  - Inside the parameter list of an anonymous function, a `|` at bracket depth zero closes the list. A parameter type whose error set has two or more items is enclosed in parentheses (`|f: (fn() -> Int fails Timeout | Refused)| f()`).
  - The parameters of top-level fns, local fns, and operations of traits and effects are limited to names. This is because a parameter name also serves as the label of a named argument (6.2). Values of anonymous functions have no parameter names and are called by position only (6.2), and an fn in an impl or a handler is called with the labels of the declaration it implements (10.2, 8.2; experimental `dyn-handler`: and a `dyn handler` member is opened with the labels of its declaration, `[effect.dyn-handler]`), so making their parameters patterns loses nothing.

- A top-level fn, a local fn, and a constructor with fields become function values when their names are written without calling them (`List.map(xs, Some)`).

## 6.2 Arguments and argument names `[fn.args]`

The name of a parameter is the argument name written at the call.

```emel
fn connect(host: String, port: Int) { ... }

connect("localhost", 5432)
connect("localhost", port: 5432)
connect(host: "localhost", port: 5432)
```

- Positional arguments come first and named arguments after.
- When the variable name and the argument name are the same, it can be shortened to `NotFound(id:)`. The same holds in patterns: `User(name:)` binds `name`.
- Constructors with named fields follow the same rule, so both `Circle(1.0)` and `Circle(radius: 1.0)` can be written.
- Parameter names are part of the public API, and renaming one is a breaking change.
- Experimental (`default-arguments`). A parameter of a top-level fn can have a default value, written after its type (`port: Int = 5432`). A call that names the fn (a direct call, `x |> f(...)`, `x |> f` and a method call) and does not pass the parameter passes the value of that expression. Any parameter except `self` can have one, in any position. On a parameter of anything other than a top-level fn it is a compile error (E1215).
- Experimental (`default-arguments`). A default expression is evaluated at each call that leaves the parameter out, after the arguments that are written, and in the order of the parameters. It sees the names of the module of the fn and the type parameters of the fn, and not the other parameters (E2101). It is checked against the type of the parameter for every instantiation of the type parameters. Its E and R are empty (E3201, E4301).
- Experimental (`default-arguments`). A default value is not part of the type of the fn. A function value has every parameter, and so has an `@export` fn that the host calls (`[ext.export]`).
- Experimental (`default-arguments`). The module of the call decides whether a parameter can be left out. In a module that does not enable the feature, a call passes every parameter (E3101), also when the fn is in a Pome that enables it (`[module.pome]`).

```emel
fn connect(host: String, port: Int = 5432, tls: Bool = False) -> String { ... }

connect("localhost")
connect("localhost", tls: True)
```

- Named arguments can be used only when calling an fn (a top-level fn or a local fn), the name of a loop expression inside its body (6.8), or a constructor referred to by name, and when calling an operation on a capability value (`log.info(msg: "hi")`, where the argument names are the parameter names in the declaration of the effect operation). Function values such as local variables and lambdas have no parameter names (the function type `fn(A) -> B` has no names), so they can be called with positional arguments only (E3103).
- A wrong number of arguments, or a call that does not pass a parameter without a default value, is E3101, a label with no matching parameter is E3103, and passing to the same parameter twice is E3104. A call that has a label error (E3103, E3104) does not also get an error for the number of arguments.

## 6.3 Blocks and bindings `[fn.block]`

```emel
count = 0
count = count + 1 # rebinding with the same name
(evens, odds) = List.partition(xs, is_even)
pairs: List[(String, Int)] = List.zip(names, scores)
```

- A binding is written `pattern = expr`. There is no declaration keyword. A local fn (6.9) is also a binding of its name.
- Variables are immutable, and there is no reassignment. Binding the same name again makes the new binding visible from then on.
- A binding pattern is limited to patterns that always match. The same holds for parameter patterns of anonymous functions and of fns in impls and handlers (6.1; experimental `dyn-handler`: and of the implementations of `dyn handler` members). Matching that can fail is written with match. The check is the same as the exhaustiveness check (6.5), and the error shows examples of the missing patterns.
- Experimental (`ensure`). Matching that can fail can also be written with an ensure statement (`[fn.ensure]`).
- The value of a block `{ ... }` is the value of its last expression.
- The statements after a statement in the same block are its rest, and a statement that is not the last of its block is an operation on its rest: the statement and its rest `S` are the same as a match on the value of the statement, and the statement decides which arms hold `S`:

| Statement | Same as | `S` runs |
|---|---|---|
| An expression `e` | `e match { _ -> { S } }` | Always. The value of `e` is discarded |
| A binding `P = e` | `e match { P -> { S } }` | Always, because `P` always matches |

- So the names that a binding binds are visible in its rest, and an if or a match written as a statement does not hold its rest: the rest runs after it, whichever branch ran. A local fn is a binding of its name whose name is also visible in its own body (6.9).
- Experimental (`ensure`). An ensure statement is the statement whose match has an arm without `S` (`[fn.ensure]`).
- Experimental (`scoped-with`). A statement `scoped with items` is a with whose body is its rest: the statement and its rest `S` are the same as the expression `with items { S }` (`[effect.with]`), which becomes the last expression of the block. It has no value and cannot be the last statement of its block (E1117). The items are released when the block ends, those of a later scoped with first.

```emel
{
  scoped with hits = State(0)
  hits.update(|n| n + 1)
  scoped with misses = State(hits.get() * 10)
  hits.get() + misses.get()
}
```

- Bindings inside a block are not generalized, and neither are local fns. Only top-level functions and consts are polymorphic.
- A binding of an anonymous function (`f = |x| x + 1`) is not generalized, is called with positional arguments only (6.2), and cannot refer to itself, because the name is visible only after the binding.
- An anonymous function written as a statement that is not the last statement of its block is a compile error (E1112). Its value is always discarded, so it is never useful. A line that starts with `||` starts such an anonymous function (2.5), so the rule also keeps `x = a⏎|| b`, which once bound `a || b`, from binding `a` and dropping `|| b`.

## 6.4 if `[fn.if]`

```emel
label = if count > 0 { "some" } else { "none" }

if !valid { fail Invalid(input:) }
```

- if is an expression. No parentheses are needed around its condition.
- The condition is a position with the expected type Bool (`[type.rules]`), so its type is Bool or Never.
- Apart from the type of the condition, `if c { a } else { b }` is the same as the following match (`[fn.match]`), where `c` is the condition and `a` and `b` are the contents of the blocks. In `else if`, the inner if is the body of the `False` arm. An if without `else` is the same as one whose `else` is `{ () }`.

```emel
c match {
  True  -> { a }
  False -> { b }
}
```

- The rewrite gives the following rules. The type of an if without `else` is `()`, and the type of its body MUST also be `()` or `Never` (`[type.rules]`), so an if used as a value of another type MUST have an `else`. The condition is evaluated first, and only the chosen branch is evaluated (`[dyn.order]`).
- There is no ternary operator.

## 6.5 match and patterns `[fn.match]`

```emel
shape match {
  Circle(radius:) where radius > 0.0 -> 3.14 * radius * radius
  Circle(_)                          -> 0.0
  Rect(w, h)                         -> w * h
  Empty                              -> 0.0
}
```

- match is postfix and is written `expr match { arms }`. It has the same form as escape (7.3) and the same precedence, the weakest level (6.6). Even when branching on the result of a pipe, the reading direction stays left to right. Because match is an expression, it can also be written on the right-hand side of a binding.

```emel
name = users |> List.find(|u| u.id == id) match {
  Some(u) -> u.name
  None -> "guest"
}

load(id) match {
  Some(user) -> user.name
  None -> "guest"
} escape {
  DbError(_) -> "unavailable"
}
```

- In a pattern, `-` can be written before a numeric literal (`-1`, `-0x10`, `-1.5`). The expression `-1` is unary minus applied to a literal, so this rule applies only to patterns. Whitespace MAY be placed between `-` and the number (fmt removes it). It can also be written on the left-hand side of a binding, but it is refutable, so it is E3108. When what follows `-` is not a numeric literal (`-x`), it is not a pattern: in the pattern of an arm it is E1102, and on the left-hand side of a binding (`--1`, `-x`) it is E1111. The range check treats `-` and the number as one value (the minimum Int value `-2147483648` can be written). `-0.0` matches with `==`, so it matches the same values as `0.0`. There are no range patterns (`1..10`) (exhaustiveness checking would have to handle intervals of numbers; use a guard instead).
- The prefix form (`match expr { arms }`) cannot be written. Writing it is a compile error (E1401) with help that suggests the postfix form. The diagnostic points at `match`. The same holds in an operand position of an operator (`1 + match x { ... }`). The implementation recovers by reading it in the prefix form and continues type checking.
- Arms are tried from top to bottom. A match that does not cover all cases is a compile error.
- A match with no arms is not exhaustive for a value of any type, including `Never` (E3102).
- Arms with a guard (`where condition`) are not counted when judging exhaustiveness. An arm with a guard also does not cover the arms below it when judging whether those arms are redundant.
- The guard of an arm, in a match or in an escape (7.3), is a position with the expected type Bool (`[type.rules]`), so its type is Bool or Never.
- An arm fully covered by the arms above it is warned about as redundant (W3101).
- When a match is not exhaustive, examples of missing patterns are shown (`Rect(_, _)`, `[_, ..]`, `Some(None)`). The examples take the following form.
  - At a position with no constructor patterns, the constructors are not listed and only `_` is shown. At a position with constructor patterns, all missing constructors are listed.
  - The missing values at a position with only literals are shown as `_` (values other than the literals that appear).
  - Constant patterns are replaced with their values for the check, so the examples show values, not constant names.
  - Constructors with named fields are also shown by position (`Circle(_)`).
  - `[_, ..]` is a form that cannot be written in the grammar (17.6) (the rest needs a name), but it is shown as it is to describe the missing values.
  - Outside the defining module, constructor patterns of an opaque type cannot be written, so the example is `_` and the hidden constructors are not shown.
  - The examples are cut off at 64.
- An arm with a guard is also warned about as redundant (W3101) if it is covered by arms without guards above it.

| Pattern | Form | Meaning |
|---|---|---|
| Wildcard | `_` | Matches anything and binds nothing |
| Variable | `x` | Matches anything and binds it to `x` |
| Literal | `0` `-1` `"a"` | Matches when equal to the value. Float is matched with `==` (10.6), so `0.0` also matches `-0.0`, and a NaN value pattern matches no value (when judging redundant arms, NaN values are treated as the same value) |
| Constant | `MAX_SIZE` | Matches when equal to the value of the const |
| Constructor | `Empty` `Rect(w, h)` `Circle(radius: r)` | Matches values made with that constructor |
| Ignore the rest | `User(name:, ..)` | Ignores the fields not listed |
| Tuple | `(a, b)` | Matches element by element |
| List | `[]` `[x, ..rest]` `[x, ..]` | The empty list, the head and the rest, the head and the rest (not bound) |

- In a pattern for a constructor with named fields, omitting fields without writing `..` is a compile error (E3105, which lists the omitted fields). Writing more than the number of fields, or writing too few in a positional-only constructor without `..`, is E3101. Patterns for constructors with named fields MAY also be written by position.
- Interpolation cannot be written in a string in a pattern (E1105). An interpolation is not a constant, so it cannot be used for matching.
- A const pattern is matched with `==` but does not require Eq (it is not E3302).
- In a list pattern, the forms with only the rest (`[..]`, `[..rest]`) cannot be written. They mean the same as `_` and `rest`, so they are not needed.
- The arms of escape (7.3) MAY handle only some of the errors, so exhaustiveness is not required. Only redundant arms are warned about.

## 6.6 Operators `[fn.operator]`

The precedence is as follows. Operators higher in the table bind more tightly.

| Rank | Kind | Operators | Associativity |
|---|---|---|---|
| 1 | Postfix | `f(x)` `x.name` `x?` `x!` | |
| 2 | Unary | `!x` `-x` | |
| 3 | Multiplicative | `*` `/` `%` | Left associative |
| 4 | Additive | `+` `-` | Left associative |
| 5 | Comparison | `==` `!=` `<` `<=` `>` `>=` | Non-associative |
| 6 | Logical and | `&&` | Left associative, short-circuit evaluation |
| 7 | Logical or | `\|\|` | Left associative, short-circuit evaluation |
| 8 | Pipe | `\|>` | Left associative |
| 9 | escape and match | `expr escape { ... }` `expr match { ... }` | Left associative |

- Arithmetic operators can be used only on Int, Int64, UInt8, UInt, UInt64 and Float (otherwise E3003). Both sides MUST have the same type, and there is no implicit conversion.
- Unary minus can be used only on Int, Int64 and Float. Unary minus on UInt8, UInt or UInt64 is a compile error (E3003); write `0 - x` instead.
- On UInt8, UInt and UInt64, `+`, `-` and `*` wrap around modulo 2^n, where n is the width of the type (`0 - 1` is the largest value); `/` and `%` are the quotient and the remainder of unsigned division; and `<` `<=` `>` `>=` compare unsigned values.
- If the type of an operand of an arithmetic operator or unary minus is still undetermined after inference of the definition finishes, it is Int. There are no type parameters that abstract over numeric types.
- There are no bitwise operators. They are written with core functions (`Int.bit_and`, `Int.bit_or`, `Int.bit_xor`, `Int.bit_not`, `Int.shift_left`, `Int.shift_right` (sign-preserving), and `Int.shift_right_unsigned`; Int64 has the same ones, and UInt8, UInt and UInt64 have them without `shift_right_unsigned`, since their `shift_right` fills with 0). They can be written with a pipe, as in `flags |> Int.bit_and(MASK)`.
- The shift amount of the shift functions is Int, even in the versions for the other integer types. A negative shift amount is a defect. A shift amount at least the width of the type (8, 32 or 64) shifts out all bits: `shift_left` and `shift_right_unsigned` give 0, and `shift_right` gives 0 or -1 depending on the sign (the amount is not taken modulo the width). The result of `shift_right_unsigned` is read as a signed value (`Int.shift_right_unsigned(-1, 0)` is -1).
- `==` and `!=` can be used on types that satisfy Eq, and ordering comparisons on types that satisfy Ord and on Float, which does not satisfy Ord and whose `<` `<=` `>` `>=` are built-in operators (`[trait.builtin]`).
- The operand of `!` is a position with the expected type Bool (`[type.rules]`), so its type is Bool or Never. The type of `!x` is Bool.
- Experimental (`option-error-operators`). Postfix `?`, `?T?` and `!` have Rank 1 precedence (tighter than unary `!x`, comparisons, and `|>`). Thus `!flag_opt!` parses as `!(flag_opt!)`, and `users.find(id)! |> format_user` as `(users.find(id)!) |> format_user`. A postfix operator after a pipeline applies to its last stage only: `s |> Int.parse?ParseError?` is `s |> (Int.parse?ParseError?)`, and `?ParseError?` on the whole pipeline is written `(s |> Int.parse)?ParseError?`. In a comparison, `x == opt!` parses as `x == (opt!)`, not `(x == opt)!`, which would apply `!` to a Bool, and `x == e?T?` parses as `x == (e?T?)`, not `(x == e)?T?`. Both operands of a comparison have the same type, so for `e: A fails T` the first reading needs `x: Result[A, T]` and the second `x: A`; unless an operand has type Never, at most one of them is well typed, and the same holds for `?`. When the written form with `?` or `?T?` is a type mismatch, the help of E3001 suggests the parenthesized form. A line break MUST NOT precede postfix `?` or `!`, or the name or the closing `?` of `?T?` (`[lex.continuation]`).
- `a && b` is the same as `if a { b } else { False }`, and `a || b` is the same as `if a { True } else { b }` (`[fn.if]`). So the type of the whole is Bool, and the right side is evaluated only when the left side does not determine the result.
- Operators cannot be defined for user-defined types. Write a function instead, such as `Money.add(a, b)`.
- `+` cannot be used to concatenate strings. Use interpolation (`"#{a}#{b}"`) or `String.concat`.

## 6.7 Pipe `[fn.pipe]`

`x |> f(a)` is the same as `f(x, a)`. The value on the left goes into the first positional argument of the call on the right. If the right side is not a call, `x |> f` is `f(x)`.

```emel
scores
  |> List.filter(is_valid)
  |> List.fold(from: 0, f: add)
```

## 6.8 Repetition `[fn.loop]`

- There is no while. Repetition is written with recursion, with a loop expression (below), with functions such as `List.map` and `List.fold`, or, over the values that a generator yields, with `for` (below).
- A tail call to the function itself is guaranteed not to consume stack. For a local fn, a call to its own name inside its body, where the name refers to that local fn, is a call to itself. For a loop expression, a call to its name inside its body is a call to itself. The same holds for functions that contain suspend operations.
- Tail calls between mutually recursive functions are not guaranteed. The compiler detects them and warns.

The tail positions are the following.

- The last expression of the block of a function body, and the last expression of the body of a loop expression
- The body of each arm of a match or an escape in tail position, and the last expression of a block in tail position

An if, `&&` and `||` are evaluated as a match (`[fn.if]`, `[fn.operator]`), so both branches of an if in tail position and the right-hand side of `&&` and `||` in tail position are also tail positions.

Experimental (`ensure`). An ensure statement and the rest of its block are evaluated as an if or a match (`[fn.ensure]`), so in a block in tail position, the last expression of the rest and the last expression of the instead block are also tail positions.

- Experimental (`option-error-operators`). The operand of postfix `!` is not a tail position, because the match on its value runs after it. The operand of postfix `?` or `?T?` is inside the target of the escape that the operator stands for (`[error.escape]`), so it is not a tail position either. A call to the function itself there does not look like a tail call, because the type of the whole is not the type of the call. A call to the name of a loop expression in any of these operands is E3111 (`onto(..)!`, `onto(..)?`, `onto(..)?T?`).

The following are not tail positions.

- The body of an anonymous function, the body of a local fn and the body of a loop expression, as positions of the enclosing function (a call there to the enclosing function is not a call to the function itself)
- The target expression of `escape` (the escape arms can run after it)
- The body of `with` (the handler's release runs after it), and so the rest of a scoped with (Experimental, `scoped-with`)

A call to the function itself looks like a tail call when it would be in tail position if the target of an `escape` were in the position of the `escape`, and the body of a `with` in the position of the `with`, at any depth of nesting. `emela lint` reports such a call that is not in tail position, because it is not guaranteed not to consume stack (W3102, `[cmd.lint]`).

```emel
fn walk(n: Int) -> Int {
  if n == 0 { 0 } else { with Quiet { walk(n - 1) } } # W3102
}
```

- The rule is for top-level fns and local fns. The call can be written with the name, with a pipe into the name (6.7), or as a method call that calls the function (9.4). A call to the name of a loop expression in these positions is E3111 and not W3102. A call inside a function of an impl or a handler to the trait function or the operation that it implements is not reported.
- Whether the handlers of the `with` have a release makes no difference.
- A call whose result is bound to a name (`rest = walk(n - 1)`, then `rest`) does not look like a tail call. A recursion that is meant to nest an `escape` or a `with` in each call is written in this way.

A loop expression defines a function that calls itself only in tail position, and calls it in place with initial values.

```emel
pub fn range(from: Int, to: Int) -> List[Int] {
  loop onto(to:, acc: []) {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
}
```

- A loop expression is written `loop name(p: e, ...) [signature] block`. Each element in the parentheses names a parameter and gives its initial value, in the form of a named argument (6.2): `p: e`, or `p:` for `p: p`. The same name written twice is a compile error (E3104), as for an argument given twice. The parentheses can be empty. The return type, `fails` and `uses` follow the rules of a top-level fn (9.3). A loop expression has no type parameters, attributes, `pub` or `suspend`, and `fn` is not written. Whether it suspends is decided by its R, as for any function.
- The initial values are evaluated from left to right, in the scope outside the loop expression, before the body runs. The parameters are not visible in them: in `loop go(a: 1, b: a)`, the `a` of `b: a` is the `a` outside. The body then runs with each parameter bound to its initial value, and the value of the loop expression is the value of the body.
- A call to the name runs the body again with the parameters bound to its arguments. It follows the rules of calls (6.2): the arguments are positional, in the order of the parentheses, or named by the parameter names.
- The name is visible only inside the body, not in the parentheses and not after the loop expression. The body can refer to the variables visible at the loop expression. A parameter, binding or local fn of the same name inside the body hides the name, as in 6.9, and the rules on the name below do not apply to what the hiding name refers to.
- The name can be written only as the callee of a call in tail position of the body. A call anywhere else is a compile error (E3111): a call not in tail position (`onto(..) + 1`, an argument of another call, the right-hand side of a binding, a statement that is not the last of its block), and a call inside the target of an `escape`, the body of a `with`, an anonymous function, a local fn or another loop expression that is itself in the body. An `escape` or `with` around the whole loop expression does not count: `loop go(..) { .. } escape { .. }` is allowed. The name written as a value (`List.map(xs, onto)`, `f = onto`) is a compile error (E3112). A pipe into the name (`acc |> onto(n)`, `n |> onto`) is a call to it (6.7). The name is not found by a method call (9.4).
- The type of each parameter is the monomorphic type that its initial value and the arguments of the calls to the name determine. It is not generalized (6.3). A type that they leave open, or that is needed before they determine it (a field access, 9.4), is given by the return type or by a binding with a type before the loop expression (`empty: List[Int] = []`, then `acc: empty`).

`for` runs its body for each value that a generator yields (`[api.std.generator]`).

```emel
fn first_long(out: use Yield[String, ()], lines: List[String]) -> () {
  for line <- Seq.from_list(lines) {
    if String.length(line) > 80 {
      out.yield(line)
      break
    }
  }
}
```

- `for x <- e { body }` is an expression of type `()`. e is a function that takes a capability of `Yield[Y, ()]` and yields through it: `fn(use Yield[Y, ()]) -> A`. Its result is discarded, so an A that is not determined, as when e ends with `fail` or `panic`, is not an error here (E4107). Its E and R are in those of the `for`, as those of body are. The `for` means the following, with `break` leaving the loop. e is therefore evaluated once, inside the generator, when the loop starts.

  ```emel
  with g = Generator(|out, _| e(out)) {
    loop step() {
      g.next(()) match {
        Yielded(x) -> {
          body
          step()
        }
        Done(_) -> ()
      }
    }
  }
  ```

- The left side of `<-` is an irrefutable pattern (`for (i, item) <- ...`), as that of a binding is (E3108). Its type is Y, determined by e: body is checked after e.
- The names `out` and `g` above stand for names that neither e nor body can refer to.
- A function that takes only the capability is written by its name (`for x <- ticks { ... }`). One that takes more is called in an anonymous function (`for line <- |out| first_long(out, lines) { ... }`), and code written in place is the body of one (`for x <- |out| { ... } { ... }`).
- The capability is made anew for each `for`. A local fn, and an anonymous function bound to a variable, are not generalized over the capability that they take (6.3), so passing one that was defined outside the `for` as e makes the capability leave the `for` (E4405). A top-level fn, or an anonymous function written as e, takes it.
- `break` is an expression of type Never. It ends the innermost `for` that lexically encloses it, and takes no value. It is not an error, so no `escape` catches it. Outside a `for`, and inside an anonymous function, a local fn or the right side of another `for` in the body of a `for`, it is a compile error (E3113).
- In the implementation of an fn operation whose R is not Immediate, a `for` is E4303 also when it only walks a List, because `next` is a suspend fn (`[effect.decl]`). Written in a function of its own, whose R is Immediate, it is allowed.

## 6.9 Local functions `[fn.local]`

```emel
pub fn range(from: Int, to: Int) -> List[Int] {
  ## Builds from the back, so `to - 1` cannot overflow.
  fn onto(to: Int, acc: List[Int]) -> List[Int] {
    if to <= from { acc } else { onto(to - 1, [to - 1, ..acc]) }
  }
  onto(to, [])
}
```

- A block can contain a local fn, a statement written `fn name(params) [signature] block`. Its parameters, return type, `fails` and `uses` follow the rules of a top-level fn.
- A local fn cannot have type parameters (E1213), attributes, `pub` or `suspend` (E1212).
- A local fn cannot be the last statement of its block (E1214). Nothing after it can call it.
- A doc comment (`##`) can be written before a local fn (2.2). The language server shows it on hover. Generated documentation does not include it.
- The declaration binds the name as a value. The name is visible from the declaration to the end of the block, and inside the local fn's own body. It is not visible before the declaration, so local fns cannot be mutually recursive.
- The body can refer to every variable visible at the declaration (it captures them, as an anonymous function does). A captured variable keeps the value it had at the declaration.
- A local fn is a binding, and follows the shadowing rules of 6.3. A later binding or local fn of the same name hides it. Inside its body, its name refers to itself unless a parameter of the same name hides it. It can hide a top-level fn or an imported name of the same name inside the block. None of these is warned about.
- A local fn is not generalized (6.3). The type parameters of the enclosing fn can be written in its signature and body.
- A local fn is not found by a method call (9.4), and cannot be called from a test (13.1), because its name is visible only inside its block.

## 6.10 ensure `[fn.ensure]`

```emel
fn build[K, V](pairs: List[(K, V)], count: Int) -> (Map[K, V], List[(K, V)]) {
  ensure count > 0 instead { (Empty, pairs) }
  left_count = (count - 1) / 2
  (left, rest) = build(pairs, left_count)
  ensure [(key, value), ..after] = rest instead { panic("Map: build ran out of pairs") }
  (right, remaining) = build(after, count - 1 - left_count)
  (node(key, value, left, right), remaining)
}
```

- Experimental (`ensure`). An ensure statement is written `ensure c instead { B }` (the Bool form), or `ensure P = v instead { B }` or `ensure P = v where g instead { B }` (the pattern form) (`[grammar.expr]`). The pattern form is a binding whose pattern need not match, and the instead block is the value of the block when it does not, in place of the rest. Apart from the expected type Bool of `c` (`[fn.if]`), the Bool form is the pattern form with the pattern `True` and the value `c`.
- Experimental (`ensure`). When `c` is `True`, or when `v` matches `P` and `g` is `True`, the statements after it in the same block run, with the names of `P` bound. Otherwise the block ends with the value of `B`. The condition is therefore guaranteed to the rest, which is the part of the block in which the names of a binding written in its place would be visible (`[fn.block]`).
- Experimental (`ensure`). The statements after an ensure statement in the same block are its rest. An ensure statement and its rest are the same as the following expression, which takes their place as the last statement of the block. `c`, `P`, `v` and `g` are as written, `B` is the contents of the instead block, and `S` is the rest.

| Form | Same as |
|---|---|
| `ensure c instead { B }` | `if c { S } else { B }` |
| `ensure P = v instead { B }` | `v match { P -> { S } ⏎ _ -> { B } }` |
| `ensure P = v where g instead { B }` | `v match { P where g -> { S } ⏎ _ -> { B } }` |

- Experimental (`ensure`). A block with several ensure statements is rewritten from the last one to the first, which gives nested if and match expressions.
- Experimental (`ensure`). An ensure statement leaves only the block it is written in. It can be written in any block, for example the body of any function (a fn, a local fn, a fn of an impl or a handler, an init), of a loop expression or of a with, an anonymous function or an arm whose body is a block, the blocks of an if, the instead block of another ensure statement, and a block expression. In the outermost block of a function body, ending the block ends the call of the function. In any other block, the statements after that block run: in an arm of a match whose value is bound, the bound value is `B`.
- Experimental (`ensure`). An ensure statement in the outermost block of the body of a loop expression ends the loop expression with `B`, as the branch `{ acc }` of the if in the example of `[fn.loop]` does. It is the same rewrite, not a new way to leave a loop.
- Experimental (`ensure`). An ensure statement written as the last statement of its block is a compile error (E1116), because it has no rest.
- Experimental (`ensure`). The names bound by `P` are visible in `g` and in the rest. They are not visible in `v` or in `B`. A name of `P` hides the same name from then on, as a binding does (`[fn.block]`).
- Experimental (`ensure`). The rewrite gives the following rules.
  - The condition `c` is a position with the expected type Bool (`[type.rules]`), so its type is Bool or Never (`[fn.if]`). So is the guard `g` (`[fn.match]`).
  - `B` and the rest are the branches of the same if or match, so both have the type of the block. Either MAY have type Never (`fail`, `panic`). `B` does not give a value to the names of `P`: `ensure Some(x) = opt instead { 0 }` ends the block with `0`, and does not bind `x` to `0`.
  - `c` or `v` is evaluated first. In the pattern form, `g` is evaluated only when `v` matches `P`. Only one of the rest and `B` is evaluated (`[dyn.order]`).
  - The tail positions in the rest and in `B` are those of the block (`[fn.loop]`). A call to the name of a loop expression as the last expression of the rest is a call in tail position.
  - The match of the pattern form is exhaustive by its `_` arm. When `P` always matches and there is no guard, the `_` arm is redundant (W3101). With a guard it is not: `ensure n = count(xs) where n > 0 instead { B }` binds and checks at once.

## 6.11 Markup `[fn.markup]`

Experimental (`markup`). In a `.emelx` file, a tree of calls can be written as markup (`[grammar.markup]`). An element is a call of the fn that its tag names.

```emel
fn page(user: String) -> String {
  <div class="page">
    <h1>Hello, #{user}</h1>
    <br />
  </div>
}

# the same as
fn page(user: String) -> String {
  div(class: || "page", children: [
    || h1(children: [|| text("Hello, #{user}")]),
    || br(),
  ])
}
```

- `<f a="s" b={e} c />` is the call `f(a: || "s", b: || e, c: || c)`. A tag is looked up as the name of a value, and an attribute is a named argument (`[fn.args]`). An attribute without a value is short for one whose value is the variable of its name.
- `<f>...</f>` also passes `children`, the list of its children in order, which is empty for `<f></f>`. `<f />` does not pass `children`.
- `<>...</>` is a call of the fn `fragment` with `children`.
- A child that is an element `<g />` is `|| g()`, a hole `{e}` is `|| e`, and a run of text is `|| text("...")`, where `#{}` is the interpolation of strings. The names `fragment` and `text` are looked up in scope where the markup is written. If they are not found, it is E2101 at the opening `<>` or at the text.
- In a run of text, white space that contains a line break is removed at the start and at the end of the run, and becomes one space inside it. Other white space is kept. A run that is empty then is not a child. A hole with only comments (`{# comment` and a `}` on the next line) is as if it were not written: it is not a child, and the text before and after it, with the white space around it, is one run. `"`, `\` and `#` that is not followed by `{` are ordinary characters.
- The opening and the closing tag have the same name (E1502). The names of tags and attributes are lower names, so they have no `-` and are not reserved words (`[kw.reserved]`, `[kw.future]`): `<input type="text" />` is E1503, and a parameter named `type_` is written `type_="text"`.
- The types, E, R, the order of evaluation and the diagnostics are those of the calls. An error of an argument is reported at its attribute, and a missing argument at the element.
