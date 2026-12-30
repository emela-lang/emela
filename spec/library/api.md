# API of the bundled core and std `[api]`

This document defines the API of the `.emel` sources bundled with the compiler. Chapter 15 (`[lib]`) defines the scope of the standard library, how it is divided into layers, and the API conventions (`[lib.api-rules]`); this document defines the declarations, signatures, and behavior of the individual modules. If Chapter 15 and this document disagree, Chapter 15 takes precedence.

- core (`lib/core/`) is the Prelude and the modules that have `@intrinsic`. They have short names (`List`, `String`) and are usable without an import (`[lib.layers]`). The modules under `Rootstock` are not listed here.
- std (`lib/std/`) is the modules under `Std`. They are used through an import, as in `import Std.Console.{Console, SystemConsole}`.
- The "Implementation" column of the tables is informative. `intrinsic` is a declaration without a body that uses the implementation of a built-in function. `runtime` is a type whose contents the runtime holds. `Emela` is a declaration whose body is written in the source.
- The subject is the first argument, so a function can be written with a pipe, as in `xs |> List.map(f)`.
- Argument names become the labels of named arguments (`[fn.args]`). A call can be written as `List.fold(xs, from: 0, f: add)`. Names follow the conventions of `[lib.api-rules]`.

## core `[api.core]`

### Prelude (`core/prelude.emel`) `[api.prelude]`

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Bool` | `enum Bool { False, True }` | Emela | A truth value. `False < True` by the derived Ord |
| `Option` | `enum Option[A] { Some(A), None }` | Emela | A value is present or absent |
| `Ordering` | `enum Ordering { Less, Equal, Greater }` | Emela | The result of a comparison |
| `panic` | `panic(message: String) -> Never` | intrinsic | Raises a defect |
| `todo` | `todo() -> Never` | intrinsic | A defect with `not yet implemented` |
| `dbg` | `dbg[A](value: A) -> A uses { Io }` | intrinsic | Writes the debug representation to standard error and returns the value. Does not require Show. For a type that satisfies Show, the same as `inspect`; for a type that does not, the constructed form (values inside that satisfy Show use Show, functions are `<fn>`) |
| `inspect` | `inspect[A: Show](value: A) -> String` | intrinsic | The debug representation. The result of the Show implementation; a String is enclosed in `"` even at the top level |
| `ParseError` | `error ParseError(input: String)` | Emela | A malformed input to `Int.parse`, `Float.parse`, `Bool.parse`, `Instant.parse` (`[api.std.instant]`), `Duration.parse` (`[api.std.duration]`), `Number.parse` (`[api.std.dynamic.number]`), or `decode_query` (`[api.std.http.request]`). `input` is the whole input |
| `Result` | Experimental (`option-error-operators`). `enum Result[A, E] { Ok(A), Err(E) }` | Emela | A success value or a single error value (`[api.result]`). `E` MUST be a single error type (E3202) |

impl (`[trait.derive]`): ParseError has `derive Show` (its contents are shown when it reaches main or a test; `[dyn.error]`).

### List (`core/list.emel`) `[api.list]`

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `map` | `map[A, B](xs: List[A], f: fn(A) -> B) -> List[B]` | Emela | Applies `f` to each element |
| `each` | `each[A](xs: List[A], f: fn(A) -> ()) -> ()` | Emela | Calls `f` on each element, from the first to the last. Stops at the first failure |
| `filter` | `filter[A](xs: List[A], f: fn(A) -> Bool) -> List[A]` | Emela | Keeps only the elements for which `f` is True |
| `fold` | `fold[A, B](xs: List[A], from: B, f: fn(B, A) -> B) -> B` | Emela | Folds from the front |
| `length` | `length[A](xs: List[A]) -> Int` | Emela | The number of elements |
| `is_empty` | `is_empty[A](xs: List[A]) -> Bool` | Emela | Whether the list is empty |
| `get` | `get[A](xs: List[A], index: Int) -> Option[A]` | Emela | The element at `index` (0-based). `None` if out of range or negative |
| `head` | `head[A](xs: List[A]) -> Option[A]` | Emela | The first element |
| `tail` | `tail[A](xs: List[A]) -> List[A]` | Emela | The rest after the first element. Empty if the list is empty |
| `reverse` | `reverse[A](xs: List[A]) -> List[A]` | Emela | Reverse order |
| `append` | `append[A](xs: List[A], ys: List[A]) -> List[A]` | Emela | Joins two lists |
| `flatten` | `flatten[A](xss: List[List[A]]) -> List[A]` | Emela | Flattens a list of lists |
| `join` | `join(xs: List[String], sep: String) -> String` | intrinsic | Joins with `sep` in between. Formerly `String.join` |
| `partition` | `partition[A](xs: List[A], f: fn(A) -> Bool) -> (List[A], List[A])` | Emela | Splits into the True elements and the False elements |
| `any` | `any[A](xs: List[A], f: fn(A) -> Bool) -> Bool` | Emela | Whether some element gives True (stops when one is found) |
| `all` | `all[A](xs: List[A], f: fn(A) -> Bool) -> Bool` | Emela | Whether all give True (stops at False) |
| `find` | `find[A](xs: List[A], f: fn(A) -> Bool) -> Option[A]` | Emela | The first element that gives True |
| `range` | `range(from: Int, to: Int) -> List[Int]` | Emela | From `from` inclusive to `to` exclusive |
| `zip` | `zip[A, B](xs: List[A], ys: List[B]) -> List[(A, B)]` | Emela | Pairs of elements at the same position. Truncated to the shorter list |
| `unzip` | `unzip[A, B](xys: List[(A, B)]) -> (List[A], List[B])` | Emela | The sequences of the first and second components |
| `enumerate` | `enumerate[A](xs: List[A]) -> List[(Int, A)]` | Emela | Pairs with an index starting from 0 |
| `take` | `take[A](xs: List[A], n: Int) -> List[A]` | Emela | The first `n` elements. All of them if there are fewer; empty if `n` is not positive |
| `drop` | `drop[A](xs: List[A], n: Int) -> List[A]` | Emela | The rest after the first `n` elements. All of them if `n` is not positive |
| `last` | `last[A](xs: List[A]) -> Option[A]` | Emela | The last element |
| `find_index` | `find_index[A](xs: List[A], f: fn(A) -> Bool) -> Option[Int]` | Emela | The index of the first element that gives True |
| `flat_map` | `flat_map[A, B](xs: List[A], f: fn(A) -> List[B]) -> List[B]` | Emela | Joins the results of `f` for each element in order |
| `filter_map` | `filter_map[A, B](xs: List[A], f: fn(A) -> Option[B]) -> List[B]` | Emela | The values for which `f` returned Some |
| `sort_by` | `sort_by[A](xs: List[A], f: fn(A, A) -> Ordering) -> List[A]` | Emela | Sorts in the order of `f`. A stable merge sort |
| `sort` | `sort[A: Ord](xs: List[A]) -> List[A]` | Emela | Sorts in the Ord order (`sort_by(xs, Ord.compare)`). Stable |

- The operations on List take the following times on every target, with n the length of the first argument. A call of `f` counts as one step, apart from the steps inside `f`.
  - Building `[x, ..rest]` is O(1) whatever the length of `rest`, and the result shares `rest` instead of copying it. Matching `[]`, `[x, ..rest]` or `[x, ..]` is O(1), and `rest` is bound to the rest of the list, not to a copy. A list expression or a list pattern that writes k elements (`[x1, ..., xk]`, `[x1, ..., xk, ..rest]`) is O(k), apart from evaluating the expressions and matching the patterns written for the elements.
  - `is_empty`, `head` and `tail` are O(1).
  - `get`, `take` and `drop` are O(the smaller of n and their second argument), and O(1) when that argument is not positive.
  - `append(xs, ys)` is O(the length of `xs`), and the result shares `ys`.
  - `flatten(xss)` and `flat_map(xs, f)` are O(n + the length of the result).
  - `range(from, to)` is O(`to - from`), and O(1) when `to <= from`.
  - `sort_by` calls `f`, and `sort` calls `Ord.compare`, O(n log n) times, and both take O(n log n).
  - `==` and `Ord.compare` on two lists compare at most as many pairs of elements as the shorter list has.
  - `length`, `last`, `reverse`, `map`, `each`, `filter`, `fold`, `partition`, `any`, `all`, `find`, `find_index`, `filter_map`, `zip`, `unzip` and `enumerate` are O(n).
  - None of these operations uses deeper stack as the list grows. The stack used inside `f` is not counted.

impl (`[trait.builtin]`): `impl List[A: Eq]: Eq`, `impl List[A: Ord]: Ord`, `impl List[A: Show]: Show`. Ord is lexicographic (if the common prefix is equal, the shorter list is smaller), and Show is `[1, 2, 3]`. The impls for basic types and tuples are held by the compiler.

### Option (`core/option.emel`) `[api.option]`

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `map` | `map[A, B](opt: Option[A], f: fn(A) -> B) -> Option[B]` | Emela | Applies `f` to the contents |
| `and_then` | `and_then[A, B](opt: Option[A], f: fn(A) -> Option[B]) -> Option[B]` | Emela | Applies `f`, which returns an Option, and flattens |
| `or` | `or[A](opt: Option[A], default: A) -> A` | Emela | The contents, or `default` if `None` |
| `is_some` | `is_some[A](opt: Option[A]) -> Bool` | Emela | Whether it is `Some` |
| `is_none` | `is_none[A](opt: Option[A]) -> Bool` | Emela | Whether it is `None` |
| `or_fail` | `or_fail[A, E](opt: Option[A], err: E) -> A fails E` | Emela | The contents, or fails with `err` if `None` (`[error.fail]`) |

impl (`[trait.builtin]`): `impl Option[A: Eq]: Eq`, `impl Option[A: Ord]: Ord`, `impl Option[A: Show]: Show`. Ord is `None < Some(_)`, and Show is `Some(1)`, `None`.

Experimental (`option-error-operators`). The module also declares `pub error Missing derive Eq, Show`, which postfix `!` raises on `None` and postfix `?` converts into `None` (`[error.escape]`). It is not in the Prelude, and is written qualified, as `Option.Missing`.

### Result (`core/result.emel`) `[api.result]`

Experimental (`option-error-operators`). `enum Result[A, E] { Ok(A), Err(E) }` (`[api.prelude]`), where `E` MUST be a single error type (E3202). Only minimal conversion, extraction, and predicate functions are provided (`map`, `and_then`, and `map_err` are intentionally omitted).

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `ok` | `ok[A, E](r: Result[A, E]) -> Option[A]` | Emela | `Some(v)` for `Ok(v)`, `None` for `Err(_)` |
| `err` | `err[A, E](r: Result[A, E]) -> Option[E]` | Emela | `Some(e)` for `Err(e)`, `None` for `Ok(_)` |
| `or` | `or[A, E](r: Result[A, E], default: A) -> A` | Emela | The `Ok` value, or `default` if `Err` |
| `is_ok` | `is_ok[A, E](r: Result[A, E]) -> Bool` | Emela | Whether it is `Ok` |
| `is_err` | `is_err[A, E](r: Result[A, E]) -> Bool` | Emela | Whether it is `Err` |

impl (`[trait.builtin]`): `impl Result[A: Eq, E: Eq]: Eq`, `impl Result[A: Ord, E: Ord]: Ord`, `impl Result[A: Show, E: Show]: Show`. Ord is `Ok(_) < Err(_)`, and Show is `Ok(1)`, `Err(ParseError(input: "a"))`.

### String (`core/string.emel`) `[api.string]`

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `length` | `length(s: String) -> Int` | intrinsic | The number of grapheme clusters |
| `byte_size` | `byte_size(s: String) -> Int` | intrinsic | The number of UTF-8 bytes |
| `append` | `append(a: String, b: String) -> String` | intrinsic | Joins two strings |
| `concat` | `concat(parts: List[String]) -> String` | Emela | Joins all of them in order (`List.join(parts, "")`) |
| `contains` | `contains(s: String, sub: String) -> Bool` | intrinsic | Whether it contains `sub` |
| `starts_with` | `starts_with(s: String, prefix: String) -> Bool` | intrinsic | Whether it starts with `prefix` |
| `ends_with` | `ends_with(s: String, suffix: String) -> Bool` | intrinsic | Whether it ends with `suffix` |
| `split` | `split(s: String, sep: String) -> List[String]` | intrinsic | Splits at `sep`. By grapheme cluster if `sep` is empty |
| `chars` | `chars(s: String) -> List[String]` | intrinsic | A list of the grapheme clusters |
| `join` | `join(parts: List[String], sep: String) -> String` | Emela | `@deprecated`, remains for one minor version. `List.join(parts, sep)` |
| `trim` | `trim(s: String) -> String` | intrinsic | Removes leading and trailing White_Space |
| `code_points` | `code_points(s: String) -> List[Int]` | intrinsic | A list of the code point values |
| `from_code_point` | `from_code_point(n: Int) -> Option[String]` | intrinsic | `None` if not a scalar value |
| `to_ascii_lowercase` | `to_ascii_lowercase(s: String) -> String` | Emela | Converts only A to Z into a to z |
| `to_ascii_uppercase` | `to_ascii_uppercase(s: String) -> String` | Emela | Converts only a to z into A to Z |

- `split(s, "")` splits by grapheme cluster (the same result as `chars(s)`). `split("", "")` is `[]`. With a non-empty separator, `split("", ",")` is `[""]`. In both cases, `List.join(String.split(s, sep), sep) == s` holds.
- `contains`, `starts_with`, `ends_with`, and `split` match on the sequence of code points and do not look at grapheme cluster boundaries (`String.contains("e\u{301}", "e")` is True).
- In `code_points`, one grapheme cluster can produce several values. `from_code_point(n)` returns None if n is not a Unicode scalar value (0 to 0x10FFFF inclusive, excluding the surrogates 0xD800 to 0xDFFF).
- The whitespace that `trim` removes is the 25 characters with the Unicode White_Space property (U+0009 to U+000D, U+0020, U+0085, U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029, U+202F, U+205F, U+3000). U+FEFF and U+200B are not whitespace. This table is fixed and does not depend on the host's Unicode version.

### Bool (`core/bool.emel`) `[api.bool]`

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `to_string` | `to_string(b: Bool) -> String` | Emela | `"True"` / `"False"`, the same as Show |
| `parse` | `parse(s: String) -> Bool fails ParseError` | Emela | Accepts only `"True"` / `"False"`. Different case, whitespace, and `0` / `1` are `ParseError` |

### Int (`core/int.emel`) `[api.int]`

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `to_string` | `to_string(n: Int) -> String` | intrinsic | A decimal string |
| `parse` | `parse(s: String) -> Int fails ParseError` | Emela (intrinsic inside) | Decimal digits and a leading `-` or `+`. Anything else and out-of-range values are `ParseError` |
| `checked_add` | `checked_add(a: Int, b: Int) -> Option[Int]` | intrinsic | `None` on overflow |
| `checked_sub` | `checked_sub(a: Int, b: Int) -> Option[Int]` | intrinsic | `a - b`. `None` on overflow (`checked_sub(-2147483647, 2)` is `None`) |
| `bit_and` | `bit_and(a: Int, b: Int) -> Int` | intrinsic | Bitwise AND |
| `bit_or` | `bit_or(a: Int, b: Int) -> Int` | intrinsic | Bitwise OR |
| `bit_xor` | `bit_xor(a: Int, b: Int) -> Int` | intrinsic | Bitwise exclusive OR |
| `bit_not` | `bit_not(n: Int) -> Int` | intrinsic | Bitwise inversion |
| `shift_left` | `shift_left(n: Int, by: Int) -> Int` | intrinsic | Left shift. 0 if `by` is 32 or more; a defect if negative |
| `shift_right` | `shift_right(n: Int, by: Int) -> Int` | intrinsic | Arithmetic right shift. 0 or -1 if 32 or more |
| `shift_right_unsigned` | `shift_right_unsigned(n: Int, by: Int) -> Int` | intrinsic | Logical right shift. 0 if 32 or more |
| `min` / `max` | `(a: Int, b: Int) -> Int` | Emela | The smaller / the larger |
| `abs` | `abs(n: Int) -> Int` | Emela | Absolute value. The minimum value wraps around to the same value |

- `parse` treats whitespace, `_`, hexadecimal notation, and values outside the range of Int as ParseError.
- The shift amount is an Int even in the Int64 functions. A negative shift amount is a defect (`negative shift amount: -1`). If the shift amount is at least the width of the type (32 for Int, 64 for Int64), the result is the value with all bits shifted out: 0 for `shift_left` and `shift_right_unsigned`, and 0 or -1 depending on the sign for `shift_right`. The shift amount is not taken modulo the width (`Int.shift_left(1, 32)` is 0).
- The result of `shift_right_unsigned` is read as a signed value (`Int.shift_right_unsigned(-1, 0)` is -1).

### Int64 (`core/int64.emel`) `[api.int64]`

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `from_int` | `from_int(n: Int) -> Int64` | intrinsic | Creates from an Int |
| `to_string` | `to_string(n: Int64) -> String` | intrinsic | A decimal string. No suffix |
| `to_int` | `to_int(n: Int64) -> Int` | intrinsic | Wraps around to the low 32 bits |
| `checked_add` / `checked_sub` | `(a: Int64, b: Int64) -> Option[Int64]` | intrinsic | `a + b` / `a - b`. `None` on overflow |
| `bit_and` / `bit_or` / `bit_xor` | `(a: Int64, b: Int64) -> Int64` | intrinsic | Bitwise operations |
| `bit_not` | `bit_not(n: Int64) -> Int64` | intrinsic | Bitwise inversion |
| `shift_left` | `shift_left(n: Int64, by: Int) -> Int64` | intrinsic | Left shift. 0 if `by` is 64 or more; a defect if negative |
| `shift_right` | `shift_right(n: Int64, by: Int) -> Int64` | intrinsic | Arithmetic right shift. 0 or -1 if 64 or more |
| `shift_right_unsigned` | `shift_right_unsigned(n: Int64, by: Int) -> Int64` | intrinsic | Logical right shift. 0 if 64 or more |
| `min` / `max` | `(a: Int64, b: Int64) -> Int64` | Emela | The first argument if Equal |
| `abs` | `abs(n: Int64) -> Int64` | Emela | The minimum value wraps around to itself |

The shift rules are the same as for Int (`[api.int]`).

### UInt8 (`core/uint8.emel`) `[api.uint8]`

Experimental (`unsigned-int`). An 8-bit unsigned integer, 0 to 255 (`[target.number]`). The module is not found in a module that does not enable the feature (`[data.basic]`).

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `to_int` | `to_int(n: UInt8) -> Int` | intrinsic | The same value as an Int |
| `from_int` | `from_int(n: Int) -> Option[UInt8]` | intrinsic | The same value. `None` if `n` is outside 0 to 255 |
| `from_int_bits` | `from_int_bits(n: Int) -> UInt8` | intrinsic | The low 8 bits of `n` (`from_int_bits(-1)` is 255, `from_int_bits(256)` is 0) |
| `to_string` | `to_string(n: UInt8) -> String` | intrinsic | A decimal string |
| `parse` | `parse(s: String) -> UInt8 fails ParseError` | Emela (intrinsic inside) | Decimal digits and a leading `+`. Anything else, including `-`, and out-of-range values are `ParseError` |
| `checked_add` / `checked_sub` | `(a: UInt8, b: UInt8) -> Option[UInt8]` | intrinsic | `a + b` / `a - b`. `None` if the result is outside 0 to 255 |
| `bit_and` / `bit_or` / `bit_xor` | `(a: UInt8, b: UInt8) -> UInt8` | intrinsic | Bitwise operations |
| `bit_not` | `bit_not(n: UInt8) -> UInt8` | intrinsic | Bitwise inversion |
| `shift_left` | `shift_left(n: UInt8, by: Int) -> UInt8` | intrinsic | Left shift. 0 if `by` is 8 or more; a defect if negative |
| `shift_right` | `shift_right(n: UInt8, by: Int) -> UInt8` | intrinsic | Logical right shift. 0 if `by` is 8 or more; a defect if negative |
| `min` / `max` | `(a: UInt8, b: UInt8) -> UInt8` | Emela | The first argument if Equal |

### UInt (`core/uint.emel`) `[api.uint]`

Experimental (`unsigned-int`). A 32-bit unsigned integer, 0 to 2^32 - 1 (`[target.number]`). The module is not found in a module that does not enable the feature (`[data.basic]`).

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `to_int64` | `to_int64(n: UInt) -> Int64` | intrinsic | The same value as an Int64 |
| `from_int64` | `from_int64(n: Int64) -> Option[UInt]` | intrinsic | The same value. `None` if `n` is outside 0 to 2^32 - 1 |
| `from_int_bits` | `from_int_bits(n: Int) -> UInt` | intrinsic | The 32 bits of `n` read as unsigned (`from_int_bits(-1)` is 4294967295) |
| `to_int_bits` | `to_int_bits(n: UInt) -> Int` | intrinsic | The 32 bits of `n` read in two's complement (`to_int_bits(4294967295)` is -1) |
| `to_string` | `to_string(n: UInt) -> String` | intrinsic | A decimal string |
| `parse` | `parse(s: String) -> UInt fails ParseError` | Emela (intrinsic inside) | Decimal digits and a leading `+`. Anything else, including `-`, and out-of-range values are `ParseError` |
| `checked_add` / `checked_sub` | `(a: UInt, b: UInt) -> Option[UInt]` | intrinsic | `a + b` / `a - b`. `None` if the result is outside the range of UInt |
| `bit_and` / `bit_or` / `bit_xor` | `(a: UInt, b: UInt) -> UInt` | intrinsic | Bitwise operations |
| `bit_not` | `bit_not(n: UInt) -> UInt` | intrinsic | Bitwise inversion |
| `shift_left` | `shift_left(n: UInt, by: Int) -> UInt` | intrinsic | Left shift. 0 if `by` is 32 or more; a defect if negative |
| `shift_right` | `shift_right(n: UInt, by: Int) -> UInt` | intrinsic | Logical right shift. 0 if `by` is 32 or more; a defect if negative |
| `min` / `max` | `(a: UInt, b: UInt) -> UInt` | Emela | The first argument if Equal |

### UInt64 (`core/uint64.emel`) `[api.uint64]`

Experimental (`unsigned-int`). A 64-bit unsigned integer, 0 to 2^64 - 1 (`[target.number]`). The module is not found in a module that does not enable the feature (`[data.basic]`).

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `from_uint` | `from_uint(n: UInt) -> UInt64` | intrinsic | The same value as a UInt64 |
| `to_uint` | `to_uint(n: UInt64) -> Option[UInt]` | intrinsic | The same value. `None` if `n` is 2^32 or more |
| `from_int64` | `from_int64(n: Int64) -> Option[UInt64]` | intrinsic | The same value. `None` if `n` is negative |
| `to_int64` | `to_int64(n: UInt64) -> Option[Int64]` | intrinsic | The same value. `None` if `n` is 2^63 or more |
| `from_int64_bits` | `from_int64_bits(n: Int64) -> UInt64` | intrinsic | The 64 bits of `n` read as unsigned |
| `to_int64_bits` | `to_int64_bits(n: UInt64) -> Int64` | intrinsic | The 64 bits of `n` read in two's complement |
| `to_string` | `to_string(n: UInt64) -> String` | intrinsic | A decimal string. No suffix |
| `parse` | `parse(s: String) -> UInt64 fails ParseError` | Emela (intrinsic inside) | Decimal digits and a leading `+`. Anything else, including `-`, and out-of-range values are `ParseError` |
| `checked_add` / `checked_sub` | `(a: UInt64, b: UInt64) -> Option[UInt64]` | intrinsic | `a + b` / `a - b`. `None` if the result is outside the range of UInt64 |
| `bit_and` / `bit_or` / `bit_xor` | `(a: UInt64, b: UInt64) -> UInt64` | intrinsic | Bitwise operations |
| `bit_not` | `bit_not(n: UInt64) -> UInt64` | intrinsic | Bitwise inversion |
| `shift_left` | `shift_left(n: UInt64, by: Int) -> UInt64` | intrinsic | Left shift. 0 if `by` is 64 or more; a defect if negative |
| `shift_right` | `shift_right(n: UInt64, by: Int) -> UInt64` | intrinsic | Logical right shift. 0 if `by` is 64 or more; a defect if negative |
| `min` / `max` | `(a: UInt64, b: UInt64) -> UInt64` | Emela | The first argument if Equal |

- The shift amount follows the rules of `[api.int]`: a negative amount is a defect, and it is not taken modulo the width. `shift_right` fills the high bits with 0, so there is no `shift_right_unsigned` and no `abs`.
- `parse` treats whitespace, `_`, hexadecimal notation, a leading `-` (`-0` included), and values outside the range of the type as ParseError.
- Conversions are placed only between neighbouring types (`[lib.api-rules]`): UInt8 and Int, UInt and Int64, UInt64 and UInt, and UInt64 and Int64. Other conversions go through them (`UInt64.from_uint(UInt.from_int_bits(n))`).

### Float (`core/float.emel`) `[api.float]`

A conversion to Int is a defect if the result is outside the range of Int or the value is NaN or ±Infinity.

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `from_int` | `from_int(n: Int) -> Float` | intrinsic | Converts to Float (every Int is represented exactly) |
| `parse` | `parse(s: String) -> Float fails ParseError` | Emela (intrinsic inside) | The forms that `to_string` writes (`1.5`, `1e+21`, `Infinity`, `NaN`, a leading sign). Anything else is `ParseError` |
| `to_string` | `to_string(x: Float) -> String` | intrinsic | The shortest number of digits that round-trips. `.0` is added to an integer value |
| `floor` | `floor(x: Float) -> Int` | intrinsic | Rounds toward negative infinity |
| `ceil` | `ceil(x: Float) -> Int` | intrinsic | Rounds toward positive infinity |
| `round` | `round(x: Float) -> Int` | intrinsic | The nearest integer. 0.5 rounds away from 0 |
| `truncate` | `truncate(x: Float) -> Int` | intrinsic | Rounds toward 0 |
| `is_nan` | `is_nan(x: Float) -> Bool` | Emela | Whether it is NaN |
| `compare` | `compare(a: Float, b: Float) -> Ordering` | Emela | NaN is greater than any other value; two NaNs are Equal, and ±0.0 are Equal to each other |
| `min` / `max` | `(a: Float, b: Float) -> Float` | Emela | Chooses according to compare. The first argument if Equal. If one is NaN, min returns the other and max returns NaN |
| `abs` | `abs(x: Float) -> Float` | Emela | Absolute value. -0.0 becomes +0.0, and NaN stays as is |

- `floor`, `ceil`, `round`, and `truncate` are a defect if the rounded result is outside the range of Int, or if the value is NaN or ±Infinity. They neither wrap around nor saturate.
- `round` rounds 0.5 away from 0 (`Float.round(2.5)` is 3, `Float.round(-2.5)` is -3).
- `parse` reads digits, `.` and a fractional part, `e` and an exponent, a leading sign, `Infinity`, `-Infinity`, and `NaN`. `1.`, `.5`, and `inf` are ParseError.

## std `[api.std]`

### Std.Duration (`std/duration.emel`) `[api.std.duration]`

A length of time. An opaque type whose contents are an Int64 of milliseconds (`[lib.layers]`). The constructors, `add` and `subtract` wrap around on overflow by the Int64 rules; `parse` fails instead (below).

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `milliseconds` | `milliseconds(n: Int64) -> Duration` | Emela | `n` milliseconds |
| `seconds` | `seconds(n: Int64) -> Duration` | Emela | `n` seconds |
| `minutes` | `minutes(n: Int64) -> Duration` | Emela | `n` minutes |
| `hours` | `hours(n: Int64) -> Duration` | Emela | `n` hours |
| `to_milliseconds` | `to_milliseconds(d: Duration) -> Int64` | Emela | The number of milliseconds |
| `to_seconds` | `to_seconds(d: Duration) -> Int64` | Emela | The number of seconds. The fraction is truncated toward 0 |
| `add` | `add(d: Duration, other: Duration) -> Duration` | Emela | The sum |
| `subtract` | `subtract(d: Duration, other: Duration) -> Duration` | Emela | The difference. Can be negative |
| `to_string` | `to_string(d: Duration) -> String` | Emela | The number of milliseconds in decimal, with `-` before a negative one, followed by `ms` (`0ms`, `1500ms`, `-1500ms`, `5400000ms`) |
| `to_iso8601` | `to_iso8601(d: Duration) -> String` | Emela | The time part of an ISO 8601 duration (`PT1H30M`, `PT1.5S`, `-PT0.5S`), in the form below |
| `parse` | `parse(s: String) -> Duration fails ParseError` | Emela | The length of time written in `s`, in the forms below. Fails with `ParseError(input: s)` otherwise |

- `parse` reads a length of time in one of two forms: numbers with units (`unit_form`: `1h30m`, `1.5s`, `2h 30min`, `30 seconds`), and the time part of an ISO 8601 duration (`iso_form`: `PT1H30M`, `-PT1.5S`). The whole of `s` MUST match this grammar; no whitespace is allowed around it.

  ```ebnf
  duration       = unit_form | iso_form ;

  unit_form      = [ sign ] , ( "0" | { component , [ " " ] } , last_component ) ;
  component      = digits , [ " " ] , unit ;
  last_component = number , [ " " ] , unit ;
  unit           = hour | minute | second | millisecond | microsecond | nanosecond ;
  hour           = "h" | "hr" | "hour" | "hours" ;
  minute         = "m" | "min" | "minute" | "minutes" ;
  second         = "s" | "sec" | "second" | "seconds" ;
  millisecond    = "ms" | "msec" | "millisecond" | "milliseconds" ;
  microsecond    = "us" | "µs" | "μs" | "usec" | "microsecond" | "microseconds" ;
  nanosecond     = "ns" | "nsec" | "nanosecond" | "nanoseconds" ;

  iso_form       = [ sign ] , ( "P" | "p" ) , ( "T" | "t" ) , ( iso_hours | iso_minutes | iso_seconds ) ;
  iso_hours      = digits , ( "H" | "h" ) , ( iso_minutes | iso_seconds )
                 | number , ( "H" | "h" ) ;
  iso_minutes    = digits , ( "M" | "m" ) , iso_seconds
                 | number , ( "M" | "m" ) ;
  iso_seconds    = number , ( "S" | "s" ) ;

  number         = digits , [ "." , digits ] ;
  sign           = "+" | "-" ;
  digits         = digit , { digit } ;
  digit          = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
  ```

- An hour (`hour`, `iso_hours`) is 60 minutes, a minute (`minute`, `iso_minutes`) is 60 seconds, a second (`second`, `iso_seconds`) is 1000 milliseconds, a microsecond is 10⁻³ milliseconds and a nanosecond is 10⁻⁶ milliseconds. The `µ` of `µs` is U+00B5 MICRO SIGN and the `μ` of `μs` is U+03BC GREEK SMALL LETTER MU. A unit name is read whatever the number before it: `1 seconds`, `2 second` and `1.5 hour` are read.
- Duration has no unit longer than an hour. A day of the calendar is not a fixed length: a day on which daylight saving time starts or ends has 23 or 25 hours, and a leap hour, which may be inserted into UTC in place of leap seconds, would make a day of 25 hours, possibly also in the time that Instant counts (`[lib.layers]`). A week, a month and a year are made of days. Reading them as fixed lengths would let a length be mistaken for a span of the calendar, which Emela does not have. A day, a week, a month and a year are not read in either form (`1d`, `2w`, `P1D`, `P1W`, `P1M`, `P1Y`, `P1DT2H`).
- If `s` has more than 256 code points, `parse` fails without reading it.
- The only whitespace is one space (U+0020) between a number and its unit, and one space between two components of `unit_form` (`2 h 30 min` is read; `2h  30min` is not). No whitespace is allowed after the sign or anywhere in `iso_form`.
- In `unit_form` the units are lowercase only (`1H`, `30S` and `1M` are not read). In `iso_form` the letters `P`, `T`, `H`, `M` and `S` are read in either case.
- In `unit_form` the components are written from the longest unit to the shortest (hour, minute, second, millisecond, microsecond, nanosecond), and each unit is written at most once; the names of one unit are the same unit (`30s1h`, `1s2s` and `1m1min` are not read). The length is the sum of the components. `0` alone is the length 0.
- A sign applies to the whole length (`-1h30m` and `-PT1H30M` are −90 minutes). A component has no sign of its own (`PT-1.3S` and `PT1H-30M` are not read).
- Only the last component may have a fraction, as the grammar says: in `unit_form` only `last_component` has a fraction, and in `iso_form` a component followed by another is written with `digits` (`1h30.5m` and `PT1H30.5M` are read; `1.5h30m` and `PT1.5H30M` are not). The fraction of an hour or a minute has at most two digits (`1.25h`, `2.5min` and `PT1.25H` are read; `1.125h` is not). The fraction of a second, a millisecond, a microsecond or a nanosecond may have any number of digits.
- A comma is reserved for the decimal sign of a fraction (`PT1,5S`). `parse` does not read it yet, and a comma is not given any other meaning in either form. The plurals of the abbreviations (`hrs`, `mins`, `secs`, `msecs`, `usecs`, `nsecs`) are reserved as names of their units; `parse` does not read them yet.
- The length is the exact sum of the components, with the sign applied, truncated toward 0 to a whole number of milliseconds: the digits below the millisecond are dropped (`1.0009s` is 1000 milliseconds; `1.5us` and `-0.0005s` are 0).
- If the length is outside the range of Duration (an Int64 of milliseconds), `parse` fails. The numbers are read as exact numbers: a length outside the range fails, however many digits its numbers have, and does not wrap around by the rules of Int64.
- `to_iso8601` writes `-` for a negative length, then `PT`, then the hours with `H`, the minutes with `M` and the seconds with `S`, leaving out each of them whose value is 0. The minutes are 0 to 59, and the seconds are less than 60; the hours are not carried into days (`PT48H`). The seconds are written with the milliseconds as a fraction, without trailing zeros (`PT1.5S`, `PT1M0.001S`, `PT1H0.5S`). The length 0 is `PT0S`. A sign is never written on a component.
- For every Duration `d`, `parse(to_string(d)) == d` and `parse(to_iso8601(d)) == d`.
- `parse` is O(n) in the length of `s`.

impl (`[trait.derive]`, `[trait.builtin]`): `derive Eq, Ord`. The Show impl is the same as `to_string`. Encode, Decode and Shaped are in `[api.std.dynamic]` and `[api.std.shape]`.

### Std.Instant (`std/instant.emel`) `[api.std.instant]`

A point in time. An opaque type whose contents are an Int64 of milliseconds since the Unix epoch (`[lib.layers]`). The current point in time is returned by the Clock effect (this module cannot obtain it).

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `from_unix_milliseconds` | `from_unix_milliseconds(ms: Int64) -> Instant` | Emela | The point `ms` milliseconds after the Unix epoch |
| `to_unix_milliseconds` | `to_unix_milliseconds(t: Instant) -> Int64` | Emela | Milliseconds since the Unix epoch |
| `add` | `add(t: Instant, d: Duration) -> Instant` | Emela | `d` later |
| `subtract` | `subtract(t: Instant, d: Duration) -> Instant` | Emela | `d` earlier |
| `since` | `since(t: Instant, earlier: Instant) -> Duration` | Emela | The length from `earlier` to `t` |
| `to_string` | `to_string(t: Instant) -> String` | Emela | The date and time in UTC (`2025-10-12T03:04:05.678Z`). The format is below |
| `parse` | `parse(s: String) -> Instant fails ParseError` | Emela | The point in time written in `s`, in the form below. Fails with `ParseError(input: s)` otherwise |

- `to_string` writes `YYYY-MM-DDTHH:MM:SS.sssZ`: the year, the month (2 digits), the day (2 digits), the hour (2 digits, 00 to 23), the minute (2 digits), the second (2 digits, 00 to 59) and the milliseconds (always 3 digits), with the separators `-`, `T`, `:`, `.` and the suffix `Z` as written. Dates are counted in the proleptic Gregorian calendar.
- If the year is 0 to 9999, it is written as 4 digits (`0000` to `9999`). The result is then a `date-time` of RFC 3339 whose offset is `Z`.
- If the year is outside 0 to 9999, it is written as a sign (`+` or `-`) followed by the absolute value zero-padded to at least 6 digits (`+010000-01-01T00:00:00.000Z`, `-000001-12-31T00:00:00.000Z`). This is the expanded representation of the year of ISO 8601, and the result is not a `date-time` of RFC 3339. A year whose absolute value has more than 6 digits is written with all its digits, without padding. Every value of Instant is written by these rules, without a range limit.
- `parse` reads a date and time with an offset from UTC, by this grammar. The whole of `s` MUST match it; no whitespace is allowed around it.

  ```ebnf
  date_time = date , ( "T" | "t" | " " ) , time , offset ;
  date      = year , "-" , digit2 , "-" , digit2 ;
  year      = digit4 | sign , digit6 , { digit } ;
  time      = digit2 , ":" , digit2 , [ ":" , digit2 , [ "." , digit , { digit } ] ] ;
  offset    = "Z" | "z" | [ " " ] , sign , digit2 , [ ( ":" , digit2 , [ ":" , digit2 ] ) | ( digit2 , [ digit2 ] ) ] ;
  sign      = "+" | "-" ;
  digit6    = digit2 , digit2 , digit2 ;
  digit4    = digit2 , digit2 ;
  digit2    = digit , digit ;
  digit     = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
  ```

- The fields are read as the date and the time of day at the given offset, in the proleptic Gregorian calendar. The month is 01 to 12, the day is 01 to the number of days of that month in that year, the hour is 00 to 23, the minute is 00 to 59, and the second is 00 to 59; an omitted second is 00. The hour of the offset is 00 to 23, its minute is 00 to 59, and its second is 00 to 59. An offset written with the hour only (`+09`) has the minute 00 and the second 00, and an offset written with the hour and the minute (`+09:00`, `+0900`) has the second 00. `Z`, `z`, and a numeric offset whose hour, minute and second are all 00 (`+00:00`, `-0000`, `+00`, `+00:00:00`, `-000000`) are the offset 0. `-00:00`, which RFC 3339 uses for an unknown local offset, is also the offset 0.
- If `s` has more than 256 code points, `parse` fails without reading it.
- The separator between the date and the time, and the space before the offset, are one space (U+0020). No other whitespace is allowed.
- A year written with a sign is that many years after (`+`) or before (`-`) the year 0. The sign `-` with the value 0 (`-000000`) is not read. A year of 4 digits is 0000 to 9999.
- A comma is reserved for the decimal sign of the fraction (`03:04:05,678`). `parse` does not read it yet, and a comma is not given any other meaning in this form.
- The fraction of a second is read to the millisecond: the first three digits are the milliseconds (fewer digits are padded with zeros on the right), and the digits after the third are dropped. The result is the latest millisecond that is not later than the time written.
- The point in time is the date and time minus the offset. If it is outside the range of Instant (an Int64 of milliseconds), `parse` fails. The fields are read as exact integers: a year of any number of digits (with any number of leading zeros) that is outside the range fails, and does not wrap around by the rules of Int64. The milliseconds depend only on the first three digits of the fraction, however many digits follow.
- For every Instant `t`, `parse(to_string(t)) == t`.
- `parse` is O(n) in the length of `s`.

impl (`[trait.derive]`, `[trait.builtin]`): `derive Eq, Ord`. The Show impl is the same as `to_string`. Encode, Decode and Shaped are in `[api.std.dynamic]` and `[api.std.shape]`.

### Std.Bytes (`std/bytes.emel`) `[api.std.bytes]`

The value layer (`[lib.layers]`). An immutable sequence of bytes. Each byte is an `Int` from 0 to 255.

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Bytes` | `opaque type Bytes` | intrinsic | A sequence of bytes |
| `empty` | `empty() -> Bytes` | Emela | The sequence of no bytes |
| `from_list` | `from_list(xs: List[Int]) -> Option[Bytes]` | intrinsic | The bytes in the order of `xs`. `None` if an element is outside 0 to 255 |
| `to_list` | `to_list(b: Bytes) -> List[Int]` | intrinsic | The bytes in order |
| `size` | `size(b: Bytes) -> Int` | intrinsic | The number of bytes |
| `is_empty` | `is_empty(b: Bytes) -> Bool` | Emela | Whether there are no bytes |
| `get` | `get(b: Bytes, index: Int) -> Option[Int]` | intrinsic | The byte at `index` (0-based). `None` if out of range or negative |
| `slice` | `slice(b: Bytes, from: Int, to: Int) -> Bytes` | intrinsic | The bytes from `from` inclusive to `to` exclusive. Both are clamped to 0 to `size(b)`; empty if `from` is not less than `to` |
| `append` | `append(a: Bytes, b: Bytes) -> Bytes` | Emela | The bytes of `a`, then those of `b` |
| `concat` | `concat(parts: List[Bytes]) -> Bytes` | intrinsic | The bytes of all of them in order |
| `encode_utf8` | `encode_utf8(s: String) -> Bytes` | intrinsic | The UTF-8 encoding of `s`. No BOM is added |
| `decode_utf8` | `decode_utf8(b: Bytes) -> Option[String]` | Emela | The string that `b` encodes in UTF-8. `None` if `b` is not valid UTF-8. A leading BOM is kept as U+FEFF |
| `to_hex` | `to_hex(b: Bytes) -> String` | Emela | Two lowercase hexadecimal digits per byte, with no separator (`"89504e47"`) |
| `from_hex` | `from_hex(s: String) -> Option[Bytes]` | Emela | The inverse of `to_hex`. Accepts uppercase and lowercase digits. `None` for an odd number of digits or any other character, including whitespace |
| `hex` | `hex(s: String) -> Bytes` | Emela | The bytes that `from_hex` reads from `s`. A defect if `from_hex` returns `None`. For constants written in the program (`const PNG_SIGNATURE = Bytes.hex("89504e47")`) |
| `to_base64` | `to_base64(b: Bytes) -> String` | Emela | Base64 in the standard alphabet (`A`–`Z`, `a`–`z`, `0`–`9`, `+`, `/`) of RFC 4648 section 4, padded with `=` to a multiple of 4 characters |
| `from_base64` | `from_base64(s: String) -> Option[Bytes]` | Emela | The inverse of `to_base64`. The padding is required. `None` for a length that is not a multiple of 4, misplaced padding, or any other character, including whitespace |

- The defect message of `hex` is ``Bytes.hex was given a string that is not hexadecimal: "<s>"``, where `<s>` is shown as by inspect. In a const, the name of the const is prepended (`[data.const]`).
- `size(encode_utf8(s)) == String.byte_size(s)`, and `decode_utf8(encode_utf8(s)) == Some(s)`, for every String `s`.
- Invalid UTF-8 is not replaced with the replacement character: `decode_utf8` returns `None`, so text that is read and written back is not changed silently. A sequence that encodes a surrogate (U+D800 to U+DFFF) or a value above U+10FFFF, and an overlong encoding, are not valid UTF-8.
- `size`, `get` and `is_empty` are O(1). `slice` is O(`to - from`) or less. `append` and `concat` are O(n) in the number of bytes of the result. `to_list`, `from_list`, `encode_utf8`, `decode_utf8`, `to_hex`, `from_hex`, `to_base64` and `from_base64` are O(n).

impl: `impl Bytes: Eq`, `impl Bytes: Ord`, `impl Bytes: Show`. Two Bytes are equal when they have the same bytes in the same order. Ord is lexicographic on the bytes as unsigned values (if the common prefix is equal, the shorter one is smaller). Show is the source form `Bytes.hex("89504e47")`, with the digits of `to_hex`, so the output can be pasted back as an expression. A Bytes inside another value is displayed the same way (`[Bytes.hex("00")]`).

### Std.Array (`std/array.emel`) `[api.std.array]`

The value layer (`[lib.layers]`). An immutable sequence of fixed length, read by position. Positions are 0-based.

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Array` | `opaque type Array[A]` | intrinsic | A sequence of values of type `A` |
| `empty` | `empty[A]() -> Array[A]` | Emela | The array of no elements |
| `from_list` | `from_list[A](xs: List[A]) -> Array[A]` | intrinsic | The elements in the order of `xs` |
| `to_list` | `to_list[A](a: Array[A]) -> List[A]` | intrinsic | The elements in order |
| `repeat` | `repeat[A](value: A, count: Int) -> Array[A]` | Emela | `count` copies of `value`. Empty if `count` is not positive |
| `size` | `size[A](a: Array[A]) -> Int` | intrinsic | The number of elements |
| `is_empty` | `is_empty[A](a: Array[A]) -> Bool` | Emela | Whether there are no elements |
| `get` | `get[A](a: Array[A], index: Int) -> Option[A]` | intrinsic | The element at `index`. `None` if out of range or negative |
| `set` | `set[A](a: Array[A], index: Int, value: A) -> Array[A]` | intrinsic | The elements of `a` with the one at `index` replaced by `value`. A defect if `index` is out of range or negative |
| `slice` | `slice[A](a: Array[A], from: Int, to: Int) -> Array[A]` | intrinsic | The elements from `from` inclusive to `to` exclusive. Both are clamped to 0 to `size(a)`; empty if `from` is not less than `to` |
| `append` | `append[A](a: Array[A], b: Array[A]) -> Array[A]` | Emela | The elements of `a`, then those of `b` |
| `concat` | `concat[A](parts: List[Array[A]]) -> Array[A]` | intrinsic | The elements of all of them in order |
| `reverse` | `reverse[A](a: Array[A]) -> Array[A]` | Emela | The elements in reverse order |
| `map` | `map[A, B](a: Array[A], f: fn(A) -> B) -> Array[B]` | Emela | Applies `f` to each element, from the first |
| `each` | `each[A](a: Array[A], f: fn(A) -> ()) -> ()` | Emela | Calls `f` on each element, from the first. Stops at the first failure |
| `fold` | `fold[A, B](a: Array[A], from: B, f: fn(B, A) -> B) -> B` | Emela | Folds from the first element |
| `find_index` | `find_index[A](a: Array[A], f: fn(A) -> Bool) -> Option[Int]` | Emela | The position of the first element that gives True |
| `sort_by` | `sort_by[A](a: Array[A], f: fn(A, A) -> Ordering) -> Array[A]` | Emela | Sorts in the order of `f`. Stable, with the same result as `List.sort_by` |
| `sort` | `sort[A: Ord](a: Array[A]) -> Array[A]` | Emela | Sorts in the Ord order (`sort_by(a, Ord.compare)`). Stable |
| `lower_bound` | `lower_bound[A: Ord](a: Array[A], value: A) -> Int` | Emela | In an array sorted in the Ord order, the smallest position whose element is not less than `value`: the position where `value` would be inserted to keep the order. `size(a)` if every element is less |
| `binary_search` | `binary_search[A: Ord](a: Array[A], value: A) -> Option[Int]` | Emela | In an array sorted in the Ord order, the smallest position whose element is equal to `value`. `None` if there is none |

- The defect message of `set` is ``Array.set was given position <index> in an array of size <size>``.
- `lower_bound` bisects as follows, so its result is the same on every target even when `a` is not sorted. Start with `low = 0` and `high = size(a)`. While `low < high`, let `mid = (low + high) / 2`; if the element at `mid` is less than `value`, set `low = mid + 1`, otherwise set `high = mid`. The result is `low`. It compares O(log n) times.
- `binary_search(a, value)` is `Some(i)` where `i = lower_bound(a, value)`, if `i < size(a)` and the element at `i` is equal to `value`, and `None` otherwise.
- `size`, `get` and `is_empty` are O(1). `set` is O(n), where n is `size(a)`, except as below. `slice` is O(`to - from`) or less. `append`, `concat`, `repeat`, `from_list`, `to_list`, `reverse`, `map`, `fold` and `find_index` are O(n) in the number of elements of the result or of the argument, and `sort` and `sort_by` are O(n log n).
- On the WASM and native targets, `set` MUST be O(1) when the argument `a` is a variable (a parameter or a local binding) that is not used after the call on any path, and no other variable or value that is still in use refers to the same array (a closure that captured it, a tuple, a record or a list that holds it, the state of State, or another variable bound to it). In other cases, a target MAY still update in place when it can determine that the array is not shared. The JS target always copies. The result is the same in every case.

impl: `impl Array[A: Eq]: Eq`, `impl Array[A: Ord]: Ord`, `impl Array[A: Show]: Show`. Two arrays are equal when they have equal elements in the same order. Ord is lexicographic (if the common prefix is equal, the shorter one is smaller). Show is the source form `Array.from_list([1, 2, 3])`, so the output can be pasted back as an expression. Values inside are displayed as in `[trait.builtin]` (a String in `"`). An array inside another value is displayed the same way (`[Array.from_list([1])]`).

### Std.Map (`std/map.emel`) `[api.std.map]`

A mapping from keys to values. Immutable and ordered by key (the Ord order) (`[lib.layers]`, `[open.list]` #36). An opaque type whose contents are a weight-balanced tree.

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `empty` | `empty[K, V]() -> Map[K, V]` | Emela | An empty Map |
| `from_list` | `from_list[K: Ord, V](pairs: List[(K, V)]) -> Map[K, V]` | Emela | For a repeated key, the later value |
| `insert` | `insert[K: Ord, V](m: Map[K, V], key: K, value: V) -> Map[K, V]` | Emela | Replaces an existing value |
| `remove` | `remove[K: Ord, V](m: Map[K, V], key: K) -> Map[K, V]` | Emela | Unchanged if the key is absent |
| `update` | `update[K: Ord, V](m: Map[K, V], key: K, f: fn(Option[V]) -> Option[V]) -> Map[K, V]` | Emela | Passes the current value to `f`. Removes the key on None |
| `get` | `get[K: Ord, V](m: Map[K, V], key: K) -> Option[V]` | Emela | The value of the key |
| `contains` | `contains[K: Ord, V](m: Map[K, V], key: K) -> Bool` | Emela | Whether the key is present |
| `size` | `size[K, V](m: Map[K, V]) -> Int` | Emela | The number of keys |
| `is_empty` | `is_empty[K, V](m: Map[K, V]) -> Bool` | Emela | Whether the map is empty |
| `fold` | `fold[K, V, B](m: Map[K, V], from: B, f: fn(B, K, V) -> B) -> B` | Emela | Folds in key order |
| `each` | `each[K, V](m: Map[K, V], f: fn(K, V) -> ()) -> ()` | Emela | Calls `f` on each pair in key order. Stops at the first failure |
| `any` | `any[K, V](m: Map[K, V], f: fn(K, V) -> Bool) -> Bool` | Emela | Whether some pair gives True, in key order (stops when one is found) |
| `all` | `all[K, V](m: Map[K, V], f: fn(K, V) -> Bool) -> Bool` | Emela | Whether all pairs give True, in key order (stops at False) |
| `to_list` | `to_list[K, V](m: Map[K, V]) -> List[(K, V)]` | Emela | The pairs in key order |
| `keys` / `values` | `(m: Map[K, V]) -> List[K]` / `List[V]` | Emela | In key order |
| `map_values` | `map_values[K, V, W](m: Map[K, V], f: fn(V) -> W) -> Map[K, W]` | Emela | Applies `f` to the values |
| `filter` | `filter[K, V](m: Map[K, V], f: fn(K, V) -> Bool) -> Map[K, V]` | Emela | The pairs for which `f` is True |
| `union` | `union[K: Ord, V](a: Map[K, V], b: Map[K, V]) -> Map[K, V]` | Emela | For a key in both, the value from `a` |

impl (`[trait.builtin]`): `impl Map[K: Eq, V: Eq]: Eq` (compares by contents), `impl Map[K: Show, V: Show]: Show` (`Map.from_list([(1, "a")])`).

### Std.Set (`std/set.emel`) `[api.std.set]`

A collection of values. Immutable and in Ord order. The contents are a `Map[A, ()]`.

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `empty` | `empty[A]() -> Set[A]` | Emela | An empty Set |
| `from_list` | `from_list[A: Ord](xs: List[A]) -> Set[A]` | Emela | Duplicates become one |
| `insert` / `remove` | `(s: Set[A], x: A) -> Set[A]` (`A: Ord`) | Emela | Adds / removes |
| `contains` | `contains[A: Ord](s: Set[A], x: A) -> Bool` | Emela | Whether it contains the value |
| `size` / `is_empty` | `(s: Set[A]) -> Int` / `Bool` | Emela | The number of elements / whether it is empty |
| `fold` | `fold[A, B](s: Set[A], from: B, f: fn(B, A) -> B) -> B` | Emela | Folds in order |
| `each` | `each[A](s: Set[A], f: fn(A) -> ()) -> ()` | Emela | Calls `f` on each element in order. Stops at the first failure |
| `any` | `any[A](s: Set[A], f: fn(A) -> Bool) -> Bool` | Emela | Whether some element gives True, in order (stops when one is found) |
| `all` | `all[A](s: Set[A], f: fn(A) -> Bool) -> Bool` | Emela | Whether all give True, in order (stops at False) |
| `to_list` | `to_list[A](s: Set[A]) -> List[A]` | Emela | Lists in order |
| `filter` | `filter[A](s: Set[A], f: fn(A) -> Bool) -> Set[A]` | Emela | The elements for which `f` is True |
| `union` | `union[A: Ord](a: Set[A], b: Set[A]) -> Set[A]` | Emela | The union |

impl (`[trait.builtin]`): `impl Set[A: Eq]: Eq`, `impl Set[A: Show]: Show` (`Set.from_list([1, 2])`).

### Std.Dynamic (`std/dynamic.emel`) `[api.std.dynamic]`

| Declaration | Contents | Description |
|---|---|---|
| `Dynamic` | `enum Dynamic { Null, Bool(Bool), Number(Number), Text(String), Items(List[Dynamic]), Fields(Map[String, Dynamic]), Binary(Bytes) }` | A value in no particular format |
| `Segment` | `enum Segment { Key(String), Index(Int) }` | A step of a path into a Dynamic |
| `DecodeError` | `error DecodeError(expected: String, actual: Dynamic, path: List[Segment])` | Show writes the kind of `actual`, not its contents |
| `Encode` | `trait Encode { fn to_dynamic(self) -> Dynamic; fn to_field(self) -> Option[Dynamic] }` | Derivable. `to_field` is the value written for a field of an object, and None leaves the key out; its default is `Some(to_dynamic(self))` |
| `Decode` | `trait Decode { fn from_dynamic(d: Dynamic) -> Self fails DecodeError; fn from_dynamic_all(d: Dynamic) -> Self fails DecodeErrors; fn from_absent() -> Self fails DecodeError }` | Derivable, except for opaque types. `from_dynamic` stops at the first failure. `from_dynamic_all` reports every failure; its default fails with the one failure of `from_dynamic`. `from_absent` is the value of a field whose key is missing; its default is `from_dynamic(Null)` |
| `DecodeErrors` | `error DecodeErrors(errors: List[DecodeError])` | Every failure of `from_dynamic_all`, in the order the parts were read. Never empty |
| `Attempt` | `enum Attempt[A] { Decoded(A), Failed(List[DecodeError]) }` | The result of reading one part while collecting failures |
| `attempt`, `errors_of` | `attempt[A](f: fn() -> A fails DecodeErrors) -> Attempt[A]`, `errors_of[A](a: Attempt[A]) -> List[DecodeError]` | Keep the failures of `f` instead of failing, and read them back (empty for Decoded) |
| `field_all`, `index_all` | `field_all[A](value: Dynamic, name: String, decoder) -> A fails DecodeErrors`, `index_all[A](n: Int, decoder) -> decoder` | `field` and `index` for a decoder that fails with DecodeErrors; the key or the position is added in front of the path of every failure |
| `ObjectKey` | `trait ObjectKey: Ord { fn to_key(self) -> String; fn from_key(key: String) -> Self fails DecodeError }` | The keys of a Map written as Fields |
| `string`, `bytes`, `bool`, `int`, `int64`, `uint8`, `uint`, `uint64`, `float` | `fn(value: Dynamic) -> A fails DecodeError` | Read a value of a basic type. `bytes` reads only Binary. The integer readers accept a number whose value is an integer in the range of the type (`1.0`, `1e3`). Experimental (`unsigned-int`). `uint8`, `uint` and `uint64` |
| `list`, `optional`, `dict` | `fn(decoder) -> decoder` | Read Items, Null or a value, and Fields with each value read by `decoder` |
| `index` | `index[A](n: Int, decoder) -> decoder` | Read the element `n` of Items. Fewer elements is a DecodeError |
| `items` | `items(value: Dynamic, n: Int) -> List[Dynamic] fails DecodeError` | The elements of Items that has exactly `n` elements. Any other number is `DecodeError(expected: "n items", ...)` |
| `field` | `field[A](value: Dynamic, name: String, decoder) -> A fails DecodeError` | Read the key `name` of Fields. A missing key is read as Null |
| `lookup` | `lookup(value: Dynamic, name: String) -> Option[Dynamic] fails DecodeError` | The value of the key `name` of Fields, or None if the key is missing. A value that is not Fields is a DecodeError |
| `tag` | `tag(value: Dynamic) -> String fails DecodeError` | The `"tag"` of an enum written by Encode |
| `object`, `variant` | `object(fields: List[(String, Dynamic)]) -> Dynamic`, `variant(tag: String, value: Option[Dynamic]) -> Dynamic` | Build Fields, and the form of an enum |
| `kind` | `kind(value: Dynamic) -> String` | `"null"`, `"bool"`, `"number"`, `"text"`, `"items"`, `"fields"` or `"binary"` |

impl: Bool, Int, Int64, UInt8, UInt, UInt64, Float, String, Bytes, Instant, Duration, `List[A]`, `Array[A]`, `Set[A]`, `Option[A]` and `Map[K: ObjectKey, V]` have Encode and Decode; the integer types are encoded as Number and decoded with the functions of the same names (`int`, `uint64`); String has ObjectKey. Bytes is encoded as Binary, and its Decode reads only Binary. An Instant is encoded as Text of `Instant.to_string`, and decoded from Text with `Instant.parse`. A value that is not Text fails with `DecodeError(expected: "text", ...)`, and Text that `Instant.parse` does not read fails with `DecodeError(expected: "date-time", actual: the value, path: [])`. A Duration is encoded as Text of `Duration.to_string`, and decoded from Text with `Duration.parse`, which also reads the ISO 8601 form. A value that is not Text, including a Number, fails with `DecodeError(expected: "text", ...)`, and Text that `Duration.parse` does not read fails with `DecodeError(expected: "duration", actual: the value, path: [])`. `Array[A]` and `Set[A]` are encoded as Items in their order, and decoded from Items; the Decode of `Set[A]` drops repeated elements. The Decode of `List[A]`, `Array[A]`, `Set[A]` and `Map[K, V]` defines `from_dynamic_all` to read every element or value and collect their failures, and that of `Option[A]` to read its value with `from_dynamic_all`. A Float that is NaN or ±Infinity is encoded as Null. None is encoded as Null, and Null decodes as None. As a field of an object, None leaves the key out (`to_field`), and a missing key decodes as None (`from_absent`, by its default).

### Std.Dynamic.Presence (`std/dynamic/presence.emel`) `[api.std.dynamic.presence]`

| Declaration | Contents | Description |
|---|---|---|
| `Presence` | `enum Presence[A] { Absent, Null, Present(A) }` | A field that tells a missing key, null and a value apart |

impl: Eq, Ord and Show are derived. Encode: `to_dynamic` writes Absent and Null as Null and `Present(a)` as `a`; `to_field` is None for Absent, `Some(Null)` for Null, and `Some(a)` written for `Present(a)`. Decode: `from_dynamic` reads Null as Null and any other value as `Present` of the Decode of `A`; `from_absent` is Absent; `from_dynamic_all` reads the value with `from_dynamic_all`. Shaped: `Shape.Option` of the shape of `A`.

### Std.Dynamic.Number (`std/dynamic/number.emel`) `[api.std.dynamic.number]`

| Declaration | Contents | Description |
|---|---|---|
| `Number` | `opaque type Number` | A decimal number of any size and precision: a sign, digits and an exponent. Two numbers that denote the same value are equal (`1.0` and `1e0`) |
| `OutOfRange` | `error OutOfRange(number: Number)` | A number that the target type cannot hold |
| `parse` | `parse(s: String) -> Number fails ParseError` | Read a number in the JSON grammar. Fails also when the exponent is outside the range of Int |
| `from_int`, `from_int64`, `from_uint8`, `from_uint`, `from_uint64` | `from_int(n: Int) -> Number` and the same for each type | Exact. Experimental (`unsigned-int`). `from_uint8`, `from_uint` and `from_uint64` |
| `from_float` | `from_float(f: Float) -> Option[Number]` | None for NaN and ±Infinity |
| `to_int`, `to_int64`, `to_uint8`, `to_uint`, `to_uint64` | `to_int(n: Number) -> Int fails OutOfRange` and the same for each type | Fails for a number that is not an integer or is outside the range. Experimental (`unsigned-int`). `to_uint8`, `to_uint` and `to_uint64` |
| `to_float` | `to_float(n: Number) -> Float` | The nearest Float |
| `to_string` | `to_string(n: Number) -> String` | In the JSON grammar. An integer of up to 21 digits is written in full, a short fraction with a point, the rest with an exponent |

### Std.Shape (`std/shape.emel`) `[api.std.shape]`

| Declaration | Contents | Description |
|---|---|---|
| `Shape` | `enum Shape { Bool, Int, Int64, UInt8, UInt, UInt64, Float, String, Bytes, Any, List(Shape), Option(Shape), Map(key: Shape, value: Shape), Record(name: String, fields: List[Field]), Variants(name: String, variants: List[Variant]), Ref(String), Named(name: String, shape: Shape), Annotated(shape: Shape, notes: List[(String, Dynamic)]) }` | The shape of a type, without a value. The variants are named after the types they describe and are written with the module (`Shape.Int`, `Shape.List(Shape.String)`). `Any` is the shape of Dynamic. `Ref` is a record or enum that appears again inside itself. `Named` is a type known by its name with the shape of its contents (an opaque type). `Annotated` carries notes; a reader passes on the keys it does not know. Experimental (`unsigned-int`). `UInt8`, `UInt` and `UInt64` |
| `Field` | `type Field(name: String, shape: Shape)` | A field of a record or of named contents |
| `Variant` | `type Variant(name: String, contents: Contents)` | A variant of an enum |
| `Contents` | `enum Contents { NoFields, PositionalFields(List[Shape]), NamedFields(List[Field]) }` | The contents of a variant, in the form they are declared in |
| `Shaped` | `trait Shaped { fn shape_in(proxy: Option[Self], visiting: List[String]) -> Shape; fn shape(proxy: Option[Self]) -> Shape }` | Derivable. `proxy` only carries the type. `visiting` holds the names of the records and enums being read around this one, innermost first. `shape` calls `shape_in` with an empty `visiting` |
| `visit` | `visit(name: String, visiting: List[String], build: fn(List[String]) -> Shape) -> Shape` | `Ref(name)` if `name` is in `visiting`, otherwise `build` with `name` added in front |
| `of_value`, `of_parameter` | `of_value[A: Shaped](value: A) -> Shape`, `of_parameter[A: Shaped, B, E, R](f: fn(A) -> B fails E uses { R }) -> Shape` | The shape of the type of a value, and of the parameter of a function without calling it |
| `annotate` | `annotate(shape: Shape, name: String, value: Dynamic) -> Shape` | Add the note `name` after the notes of `shape`, replacing a note of the same name |
| `description`, `pattern`, `format` | `fn(shape: Shape, text: String) -> Shape` | The notes `"description"`, `"pattern"` (a regular expression) and `"format"` (`"date-time"`, `"email"`) |
| `minimum`, `maximum` | `fn(shape: Shape, n: Int) -> Shape` | The notes `"minimum"` and `"maximum"`: the least and the greatest number allowed |
| `min_length`, `max_length` | `fn(shape: Shape, n: Int) -> Shape` | The notes `"min_length"` and `"max_length"`: the length of a string, counted in code points |
| `min_items`, `max_items` | `fn(shape: Shape, n: Int) -> Shape` | The notes `"min_items"` and `"max_items"`: the number of items of a list |
| `strip` | `strip(shape: Shape) -> Shape` | `shape` without its notes and names |
| `note` | `note(shape: Shape, name: String) -> Option[Dynamic]` | The value of the note `name`, looking through names |
| `field_names` | `field_names(shape: Shape) -> List[String]` | The names of the fields of a record in declaration order, looking through notes and names; empty for any other shape |
| `name_of` | `name_of(shape: Shape) -> String` | The name of the type as it is written (`Int`, `List[String]`, `Page[Member]`) |
| `generic_name` | `generic_name(name: String, arguments: List[Shape]) -> String` | `name` followed by the names of `arguments` in brackets, or `name` alone without arguments |

impl: Bool, Int, Int64, UInt8, UInt, UInt64, Float, String, Bytes, Instant, Duration, Dynamic, `List[A]`, `Array[A]`, `Set[A]`, `Option[A]` and `Map[K, V]` have Shaped. The shape of Instant is `Named("Instant", Shape.format(Shape.String, "date-time"))`. The shape of Duration is `Named("Duration", Shape.String)`. It has no `format` note, because the text that Encode writes (`1500ms`) is not an ISO 8601 duration. The shape of Bytes is `Bytes`, and the shapes of `Array[A]` and `Set[A]` are `List` of the shape of `A`. The impls of `List`, `Array`, `Set`, `Option` and `Map` pass `visiting` on to their type arguments.

- Experimental (`unsigned-int`). A module that does not enable the feature does not see the variants `UInt8`, `UInt` and `UInt64` (`[data.basic]`). Its matches on Shape do not count them: a match that covers every other variant is exhaustive (`[fn.match]`), and a value of these variants that reaches it matches no arm, which is a defect (`[dyn.order]`).

The notes defined by `Std.Shape` are `"description"`, `"pattern"`, `"format"`, `"minimum"`, `"maximum"`, `"min_length"`, `"max_length"`, `"min_items"` and `"max_items"`, each with the value its function above writes. Notes are only described: the notes do not change which values a shape describes, and nothing in `Std.Shape` checks them. Other notes may be added with `annotate`.

### Std.Json (`std/json.emel`) `[api.std.json]`

| Declaration | Contents | Description |
|---|---|---|
| `SyntaxError` | `error SyntaxError(message: String, offset: Int)` | Text that is not JSON. `offset` counts code points from the start of the input |
| `parse` | `parse(s: String) -> Dynamic fails SyntaxError` | Read one JSON value (RFC 8259), with whitespace allowed around it. Numbers are read with `Std.Dynamic.Number.parse`. For a key repeated in an object, the later value is kept. Never gives Binary |
| `to_string` | `to_string(value: Dynamic) -> String` | Write `value` as JSON without whitespace. Keys come in the order of the Map. A string escapes `"`, `\` and the control characters, and keeps every other character as it is. Binary is written as a string of `Bytes.to_base64` |
| `decode` | `decode[A: Decode](text: String) -> A fails SyntaxError \| DecodeError` | `parse`, then `Decode.from_dynamic` |
| `decode_all` | `decode_all[A: Decode](text: String) -> A fails SyntaxError \| DecodeErrors` | `parse`, then `Decode.from_dynamic_all` |
| `encode` | `encode[A: Encode](value: A) -> String` | `Encode.to_dynamic`, then `to_string` |

### Std.State (`std/state.emel`) `[api.std.state]`

The mutable state of `[effect.state]`. The handler State is built in.

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `State` (effect) | `effect State[S] { fn get() -> S; fn set(value: S) -> (); fn update(f: fn(S) -> S) -> () }` | Emela | Reads and writes a state of type `S` |
| `State` (handler) | `@intrinsic handler State[S](initial: S): State[S]` | intrinsic | Opens a state whose initial value is `initial`. Its release does nothing |
| `run` | `run[S, A, E, R](initial: S, body: fn() -> A fails E uses { State[S], R }) -> (A, S) fails E uses { R }` | Emela | `@deprecated`, remains for one minor version. Opens `State(initial)` without a name, runs `body`, and returns the value and the final state. On failure, the state is discarded |

```emel
import Std.State.{State}

fn count() -> Int uses { State[Int] } {
  st <- State[Int]
  st.update(|n| n + 1)
  st.get()
}

fn bump(c: use State[Int]) {
  c.update(|n| n + 1)
}

fn main() {
  with State(0) {
    n = count()
  }
  with hits = State(0), misses = State(0) {
    bump(hits)
    last = (hits.get(), misses.get())
  }
}
```

### Std.Console (`std/console.emel`, `std/console.c`) `[api.std.console]`

The platform layer and the test layer (`[lib.layers]`).

| Declaration | Contents | Description |
|---|---|---|
| `Console` | `effect Console { fn print_line(text: String) -> (); fn print_error_line(text: String) -> () }` | Writes one line at a time to standard output and standard error. Does not fail |
| `SystemConsole` | `handler SystemConsole: Console` | The host's standard output and standard error (`console.log` and `console.error` on JS, `stdout` and `stderr` on native). What it uses on WASM is in `[target.wasm.external]`. Has no state |
| `TestConsole` | `handler TestConsole: Console` | Appends the lines of `print_line` to `State[List[String]]` in the order written. Discards `print_error_line`. Listed together with an item `State(...)` (`[effect.state]`) |

```emel
import Std.Console.{Console, SystemConsole}

fn main() {
  with SystemConsole {
    console <- Console
    console.print_line("hi")
  }
}
```

- Console writes one line meant for people at a time. To write to the output streams of the process without a line ending, use Stdout and Stderr of `Std.Process` (`[api.std.process]`). Writes mixed between SystemConsole and SystemStdout or SystemStderr keep their order.
- On a page host, SystemConsole writes with `console.log` and `console.error`, as on any JS host without standard output.

### Std.Process (`std/process.emel`, `std/process.mjs`, `std/process.c`) `[api.std.process]`

The platform layer and the test layer (`[lib.layers]`). What the process has exactly one of.

| Declaration | Contents | Description |
|---|---|---|
| `Args` | `effect Args { fn get(index: Int) -> Option[String]; fn list() -> List[String] }` | The arguments of the process, in order, without the name of the program. `list` returns all of them, and `get` the one at `index` (from 0), or `None` when `index` is out of range |
| `SystemArgs` | `handler SystemArgs: Args` | The arguments given by the host. Has no state |
| error | `InvalidInput`, `StdinFailure(message: String)` | InvalidInput when standard input is not valid UTF-8. StdinFailure when the host cannot read standard input; `message` is the host's text |
| `Stdin` | `effect Stdin { suspend fn read_line() -> Option[String] fails InvalidInput \| StdinFailure; suspend fn read_text() -> String fails InvalidInput \| StdinFailure }` | Reads standard input as text (UTF-8). `read_line` returns the next line without its line terminator, and `None` at the end of the input. `read_text` returns the rest of the input, line terminators included, and `""` at the end of the input |
| `SystemStdin` | `handler SystemStdin: Stdin` | The standard input of the process. `process.stdin` on JS and file descriptor 0 on native. Requires Async and `Io`. Has no state |
| `StdinLines` | `type StdinLines(lines: List[String])` | The state of TestStdin: the lines not read yet |
| `TestStdin` | `handler TestStdin: Stdin` | Kept in `State[StdinLines]` and resumes immediately. Does not raise InvalidInput or StdinFailure |
| `Stdout` | `effect Stdout { fn print(text: String) -> (); fn print_line(text: String) -> () }` | Writes to the standard output of the process. `print` writes `text` as is, and `print_line` writes `text` followed by `\n`. Does not fail |
| `Stderr` | `effect Stderr { fn print(text: String) -> (); fn print_line(text: String) -> () }` | The same for the standard error of the process |
| `SystemStdout` | `handler SystemStdout: Stdout` | File descriptor 1, written synchronously, on JS, `stdout` on native, and `write-via-stream` of `wasi:cli/stdout@0.3.0` on WASM. Has no state |
| `SystemStderr` | `handler SystemStderr: Stderr` | File descriptor 2, written synchronously, on JS, `stderr` on native, and `write-via-stream` of `wasi:cli/stderr@0.3.0` on WASM. Has no state |
| `StdoutText` | `type StdoutText(text: String)` | The state of TestStdout: everything written so far |
| `StderrText` | `type StderrText(text: String)` | The state of TestStderr: everything written so far |
| `TestStdout` | `handler TestStdout: Stdout` | Appends what is written to `text` of `State[StdoutText]`, with `\n` after the text of `print_line` |
| `TestStderr` | `handler TestStderr: Stderr` | Appends what is written to `text` of `State[StderrText]`, with `\n` after the text of `print_line` |
| `ExitCode` | `opaque type ExitCode` | The exit code of a program. Its contents are an Int from 0 to 255 |
| `exit_code` | `exit_code(code: Int) -> ExitCode` | The exit code `code`. A `code` outside 0 to 255 is a defect. Implemented in Emela |
| `exit_code_to_int` | `exit_code_to_int(code: ExitCode) -> Int` | The number of the exit code. Implemented in Emela |
| `EXIT_SUCCESS` | `const EXIT_SUCCESS: ExitCode` | `exit_code(0)` |
| `EXIT_FAILURE` | `const EXIT_FAILURE: ExitCode` | `exit_code(1)` |
| `Process` | `layer Process { Platform(), SystemArgs, SystemStdin, SystemStdout, SystemStderr, SystemEnv, SystemFileSystem, SystemTcp(), SystemCommand }` | Platform and the System handlers that need a process. Requires the host effects Async and `Io` and the host kind ProcessHost (`[effect.host]`) |

- The System handlers of this section require the host kind `ProcessHost` (`[effect.host-kind]`).

Args:

- `list` of SystemArgs returns the same list on every call, and `get(index)` returns its element at `index`, or `None` when `index` is negative or not less than its length. The list is:
  - for `emela run`, the arguments written after `--` (`[cmd.build]`), on every target;
  - on native, `argv[1]` and after;
  - on JS, the arguments that the runtime's launcher passes to the runtime;
  - on WASM, the result of `get-arguments` of `wasi:cli/environment@0.3.0` without its first element;
  - `[]` for an HTTP service (`[lib.http-service]`) and under `emela test` (`[cmd.test.output]`).
- An argument that is not valid UTF-8 is decoded with each maximal invalid subsequence replaced by U+FFFD. Neither operation fails.

Stdin:

- A line ends at `\n`. The `\n`, and a `\r` immediately before it, are not part of the line. The text after the last `\n`, if not empty, is the last line. Once `read_line` has returned `None`, every later call returns `None` and every later `read_text` returns `""`.
- `read_line` and `read_text` read from the same position. `read_text` after `read_line` returns the input that follows the line.
- When a line (for `read_text`, the rest of the input) is not valid UTF-8, it is consumed and the operation fails with InvalidInput. Invalid UTF-8 is not replaced with the replacement character, as in `[api.std.bytes]`. The next `read_line` starts at the following line. U+0000 is read as is on every target.
- When the task waiting in an operation of SystemStdin is interrupted (11.5), the operation is canceled. Input that the host has already delivered is kept and returned by the next operation; no input is lost.
- Waiting for input does not stop other tasks on any target.
- SystemStdin does not hold the host open: a program that has no operation of Stdin waiting ends when its main ends, even if standard input is still open (a terminal, for example).
- Under `emela test`, standard input is not passed to the program (`[cmd.test.output]`). SystemStdin reads it as an empty input.
- `read_line` of TestStdin removes the first element of `lines` and returns it, or returns `None` when `lines` is empty. `read_text` returns the elements of `lines` joined with `\n` and sets `lines` to `[]`.

Stdout and Stderr:

- Stdout and Stderr are the output streams of the process; Console (`[api.std.console]`) writes lines meant for people. Stdout and Stderr write text without adding a line ending (`print`), and are meant for data that goes to a pipe or a file and for prompts.
- Stdout and Stderr are Immediate (9.5): their operations do not suspend.
- What is written to one stream arrives in the order written. SystemStdout and `print_line` of SystemConsole write to standard output through the same path, and SystemStderr, `print_error_line` of SystemConsole and `dbg` write to standard error through the same path, so writes mixed between them keep their order. The order relative to output that an external function writes to the host directly is not specified.
- Before SystemStderr, `print_error_line` of SystemConsole or `dbg` writes to standard error, what has been written to standard output is handed to the host, so that the two streams directed to the same destination keep the order written. Before an operation of SystemStdin waits for input, what has been written to standard output is handed to the host.
- When the program ends, in any of the ways of `[cmd.build]`, everything written so far is written out before the exit code is set.
- `\n` inside `text` is written as is; it is not converted to another line ending.
- SystemStdout and SystemStderr need a host that gives the process a standard output and a standard error. The hosts of the JS target (`[target]`) do. Their behavior on other hosts is not specified.
- When a write to standard output fails because the reader has closed it (a pipe whose reading end is closed), the operation does not return. The fiber that wrote unwinds as interrupted from that point, running the releases of its handlers from the inside out, and every other fiber of the program is interrupted (`[task.interrupt]`). After that, writes to standard output are discarded. When the unwinding of main finishes, the program exits with exit code 141 and writes nothing to standard error. The same holds for writes of `print_line` of SystemConsole to standard output.
- When a write to standard error fails because the reader has closed it, the program continues. That write and every later write to standard error (SystemStderr, `print_error_line` of SystemConsole, `dbg`, and the lines that the runtime writes when execution stops) are discarded.

ExitCode:

- A `main` whose return type is `ExitCode` chooses the exit code of the program with its value (`[dyn.error]`). Every value from 0 to 255 can be chosen, including 1 and 101. `ExitCode` is a value: making one uses no effect, and no handler is needed.
- The constants are named with the prefix `EXIT_` because a const is used through an import, not as a qualified name (`[grammar.expr]`), so its name appears in user code on its own.
- The upper bound 255 comes from the exit status of POSIX processes and the argument of `exit-with-code` of WASI, which are 8 bits wide.

impl (`[trait.derive]`): StdinLines has `derive Eq, Show`. Both errors have `derive Show`.

impl of `ExitCode` (`[trait.derive]`, `[trait.builtin]`): `derive Eq, Show`. The Show impl gives `ExitCode(2)`.

```emel
import Std.Console.{Console}
import Std.Process.{Args, Stdin, InvalidInput, StdinFailure}

fn quote(prefix: String) -> () fails InvalidInput | StdinFailure uses { Console, Stdin } {
  stdin <- Stdin
  console <- Console
  stdin.read_line() match {
    None -> ()
    Some(line) -> {
      console.print_line("#{prefix}#{line}")
      quote(prefix)
    }
  }
}
```

```emel
import Std.Process.{Process, Stdout}

fn main() {
  with Process() {
    stdout <- Stdout
    stdout.print("Hello, ")
    stdout.print_line("alice!")
  }
}
```

### Std.Clock (`std/clock.emel`, `std/clock.mjs`, `std/clock.c`) `[api.std.clock]`

| Declaration | Contents | Description |
|---|---|---|
| `Clock` | `effect Clock { suspend fn sleep(ms: Int) -> (); fn now() -> Instant }` | Waits (a negative value is the same as 0). The current point in time |
| `SystemClock` | `handler SystemClock: Clock` | `sleep` waits on `setTimeout` through an `@external suspend fn` (an interruption clears the timer, `[ext.call]`), and `now` is `Date.now()` (`timespec_get` on native). On native, `sleep` waits on a timer of the runtime's event loop (`em_after`); when interrupted, it completes at once and clears the timer (`[ext.c-host]`). What it uses on WASM is in `[target.wasm.external]`. Has no state. Requires Async (`[effect.async]`) and `Io` (`[effect.host-access]`) |
| `TestClock` | `handler TestClock: Clock` | The time is a virtual time in `State[Instant]` (`[effect.state]`). `sleep(ms)` waits until the virtual time reaches its scheduled wake-up time, and `now` is the virtual time |

- The time that sleep waits follows the precision of the timer, and its accuracy is not guaranteed.
- When a TestClock sleep wakes up, if the time in the state is already later than the wake-up time, the time is not advanced (nor moved back).

### Std.Random (`std/random.emel`, `std/random.mjs`, `std/random.c`) `[api.std.random]`

| Declaration | Contents | Description |
|---|---|---|
| `Random` | `effect Random { fn int() -> Int; fn float() -> Float }` | A value uniform over the whole range of Int. A value uniform over 0 inclusive to 1 exclusive |
| `SystemRandom` | `handler SystemRandom: Random` | Draws with `crypto.getRandomValues` on JS, and `arc4random_buf` (macOS) or `getrandom` (Linux) on native. What it uses on WASM is in `[target.wasm.external]`. Has no state |

- `float` of SystemRandom returns a uniform 53-bit integer divided by 2^53. Every value from 0 inclusive to 1 exclusive in steps of 2^-53 appears with the same probability.

### Std.Env (`std/env.emel`, `std/env.mjs`, `std/env.c`) `[api.std.env]`

| Declaration | Contents | Description |
|---|---|---|
| `Env` | `effect Env { fn get(name: String) -> Option[String] }` | The value of an environment variable. `None` if it is not set. An empty value is `Some("")` |
| `SystemEnv` | `handler SystemEnv: Env` | Reads `process.env` on JS and `getenv` on native. What it uses on WASM is in `[target.wasm.external]`. Has no state |

- The System handler requires the host kind `ProcessHost` (`[effect.host-kind]`).
- `get` of SystemEnv sees only names set as environment variables of the process. Even on the JS host, it does not pick up names from the object prototype (such as `toString`) as values.

### Std.Task (`std/task.emel`) `[api.std.task]`

Concurrency (`[task]`). Used with `import Std.Task.{Tasks}`.

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Task` | `@external type Task[A] uses Tasks` | runtime | A task started in a group. A capability-bound type of Tasks: cannot leave the with of the group (`[task.group]`) |
| `Tasks` (effect) | `@intrinsic effect Tasks[E, R] { fn start[A](f: fn() -> A fails E uses { R }) -> Task[A]; suspend fn join[A](task: Task[A]) -> A }` | built-in | The capability to start tasks whose results are awaited, and to wait for them. Only the handler `Tasks` provides it |
| `Spawn` | `@intrinsic effect Spawn[E, R] { fn start(f: fn() -> () fails E uses { R }) -> () }` | built-in | The capability to start tasks whose results are not awaited. Only `Background` provides it |
| `Tasks` (handler) | `@intrinsic handler Tasks[E, R]: Tasks[E, R]` | intrinsic | When the body ends, interrupts the tasks left and waits until they have unwound. A failure of a task interrupts its siblings and fails the with |
| `Background` | `@intrinsic handler Background[E, R]: Spawn[E, R]`, `init(on_failure: fn(Cause[E]) -> () uses { R })` | intrinsic | When the body ends, waits until the tasks have ended. It does not close, so a start on it is never a defect. A failure of a task goes to `on_failure` (`[task.background]`) |
| `join` | `join[A](task: Task[A]) -> A` | intrinsic | Waits for the task to finish and returns its value |
| `all` | `all[A, E, R](fs: List[fn() -> A fails E uses { R }]) -> List[A] fails E uses { R }` | Emela | Runs all of them concurrently and collects the results in the original order |
| `race` | `race[A, E, R](fs: List[fn() -> A fails E uses { R }]) -> A fails E uses { R }` | Emela | Takes the first one to finish, a value or a failure, and interrupts the rest |
| `both` | `both[A, B, E, R](f: fn() -> A fails E uses { R }, g: fn() -> B fails E uses { R }) -> (A, B) fails E uses { R }` | Emela | Runs the two concurrently and returns a pair |
| `map` | `map[A, B, E, R](xs: List[A], f: fn(A) -> B fails E uses { R }) -> List[B] fails E uses { R }` | Emela | Applies `f` to each element concurrently |
| `timeout` | `timeout[A, E, R](ms: Int, f: fn() -> A fails E uses { R }) -> Option[A] fails E uses { Clock, R }` | Emela | Waits up to `ms` milliseconds. If `f` does not finish in time, interrupts it and returns `None` |

- `all` and `map` start all tasks first, then join them in the original order.
- `timeout` starts a task that puts `Some(Exit.attempt(f))` into a Queue and a task that waits ms with Clock and then puts None, and whichever was put first is the result: the value of f as `Some`, the failure of f, or `None` (`[task.combinators]`). Time is measured with the Clock handler at the call site, so inside TestClock it is measured in virtual time. The time does not run out during a computation that does not wait (`[task.combinators]`).

### Std.Exit (`std/exit.emel`) `[api.std.exit]`

How a computation ended, and `attempt`, which turns errors and defects into that value (`[task.cause]`). Used with `import Std.Exit.{Success, Failure}`.

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Exit` | `enum Exit[A, E] { Success(A), Failure(Cause[E]) }` | Emela | How a computation ended |
| `attempt` | `attempt[A, E, R](f: fn() -> A fails E uses { R }) -> Exit[A, E] uses { R }` | intrinsic | Runs `f` in place and turns Fail and Die into values. Starts no task. Does not catch an interruption of the calling task itself |

### Std.Cause (`std/cause.emel`) `[api.std.cause]`

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Cause` | `opaque type Cause[E]` | runtime | The reason a computation failed. The error inside cannot be taken out |
| `CauseKind` | `enum CauseKind { Fail, Die }` | Emela | The kind of cause |
| `kind` | `kind[E](c: Cause[E]) -> CauseKind` | intrinsic | The kind of cause |
| `to_string` | `to_string[E](c: Cause[E]) -> String` | intrinsic | `error: …`, `defect: …` |
| `raise` | `raise[A, E](c: Cause[E]) -> A fails E` | intrinsic | Raises it again. Fail fails, and Die is a defect |

impl (`[trait.derive]`): CauseKind has `derive Eq, Show`. Cause holds functions, so it does not satisfy Eq, Ord, or Show (display it with `to_string` or dbg). For the same reason, Exit of Std.Exit does not satisfy them either.

### Std.Semaphore (`std/semaphore.emel`) `[api.std.semaphore]`

Used with `import Std.Semaphore.{Semaphore}` (`[task.semaphore]`).

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Semaphore` (effect) | `@intrinsic effect Semaphore { suspend handler Permits(n: Int): Permit; handler TryPermits(n: Int): Permit fails NoPermits; fn available() -> Int }` | built-in | A fixed number of permits. `available` is the number of free permits |
| `Permit` | `@intrinsic effect Permit { fn count() -> Int }` | built-in | Permits held. `count` is how many |
| `Semaphore` (handler) | `@intrinsic handler Semaphore(permits: Int): Semaphore` | intrinsic | Makes a semaphore with that many permits |
| `NoPermits` | `error NoPermits` | Emela | TryPermits could not take the permits without waiting |
| `with_permit` | `with_permit[A, E, R](s: use Semaphore, f: fn() -> A fails E uses { R }) -> A fails E uses { R }` | Emela | `with_permits(s, 1, f)` |
| `with_permits` | `with_permits[A, E, R](s: use Semaphore, n: Int, f: fn() -> A fails E uses { R }) -> A fails E uses { R }` | Emela | Opens Permits of n, runs `f` in it, and gives them back however `f` ends |
| `try_with_permit` | `try_with_permit[A, E, R](s: use Semaphore, f: fn() -> A fails E uses { R }) -> Option[A] fails E uses { R }` | Emela | `try_with_permits(s, 1, f)` |
| `try_with_permits` | `try_with_permits[A, E, R](s: use Semaphore, n: Int, f: fn() -> A fails E uses { R }) -> Option[A] fails E uses { R }` | Emela | Runs `f` only if n permits can be taken without waiting |

### Std.Queue (`std/queue.emel`) `[api.std.queue]`

Used with `import Std.Queue.{Queue}` (`[task.queue]`).

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Queue` (effect) | `@intrinsic effect Queue[A] { suspend fn offer(value: A) -> () fails QueueClosed; suspend fn take() -> A fails QueueClosed; fn try_offer(value: A) -> Bool; fn try_take() -> Option[A]; fn size() -> Int; fn close() -> (); fn is_closed() -> Bool }` | built-in | Values in order, up to a capacity |
| `Queue` (handler) | `@intrinsic handler Queue[A](capacity: Int): Queue[A]` | intrinsic | Makes an empty queue. Its release does nothing |
| `QueueClosed` | `error QueueClosed` | Emela | The queue is closed (and, for `take`, empty) |

### Std.Deferred (removed) `[api.std.deferred]`

Removed with `[task.deferred]`.

### Std.Generator (`std/generator.emel`) `[api.std.generator]`

A generator is a computation that produces values one at a time: it stops where it yields one, and `next` continues it. Used with `import Std.Generator.{Generator, Yield, Yielded, Done}`. A program usually uses `for` (`[fn.loop]`) and `Std.Seq`.

| Declaration | Signature | Implementation | Description |
|---|---|---|---|
| `Step` | `enum Step[Y, A] { Yielded(Y), Done(A) } derive Eq, Show` | Emela | What `next` returns: a value yielded, or the value of the body |
| `Yield` | `@intrinsic effect Yield[Y, I] { suspend fn yield(value: Y) -> I }` | built-in | Stops with a Y and is given an I |
| `Generator` (effect) | `@intrinsic effect Generator[Y, I, A, E] { suspend fn next(input: I) -> Step[Y, A] fails E }` | built-in | A generator. E is an error set |
| `Generator` (handler) | `@intrinsic handler Generator[Y, I, A, E, R](body: fn(use Yield[Y, I], I) -> A fails E uses { R }): Generator[Y, I, A, E]` | intrinsic | Makes a generator from `body`. Its release closes it |

```emel
fn count(out: use Yield[Int, ()], from: Int) -> () {
  out.yield(from)
  count(out, from + 1)
}

fn main() {
  with g = Generator(|out, _: ()| count(out, 1)) {
    dbg(g.next(())) # Yielded(1)
    dbg(g.next(())) # Yielded(2)
    ()
  }
}
```

- The generator passes a capability of Yield to its body as the first argument. `out.yield(x)` stops the code that calls it with the value x, and its result is an I. Nothing provides Yield by name, and the capability cannot leave the body (`[effect.escape]`, E4405). The body can pass it to a function, to a task inside it and to a handler inside it. Where generators are nested, the capability decides which of them receives the value.
- `g.next(input)` runs the body until it yields or ends, and returns `Yielded(y)` or `Done(a)`, or fails with the failure of the body. The input of the first `next` is the second argument of the body. The input of each later one is the result of the `yield` whose value the previous `next` returned, and the code that stopped there continues.
- The body and the tasks started inside it MAY all yield. Code that yields stops there, and the values wait in the order in which they were yielded. `next` returns the first value that waits, and the code that yielded it stays stopped until the next `next`. While the generator is stopped, the other tasks inside it keep running.
- A call of `next` made while another has not returned waits, and the calls are served in the order in which they started to wait.
- A call of `next` that is interrupted before it returns leaves the line. The code it continued keeps running, and what it yields or returns goes to the next call. The input of that call has no `yield` to go to and is discarded, as is the input when the code that gave the last value has ended.
- Only Yield stops `next`. The other effects of the body (R) are requirements of the handler.
- A failure of a task inside the body while the generator is stopped reaches the body when the next `next` continues it (`[task.group]`).
- After the body has ended, `next` returns the same `Done(a)`, or ends with the same error or defect, each time.
- Closing a generator interrupts the body and the tasks inside it (`[task.interrupt]`), and waits until they have unwound: a stopped one at its `yield`, and one that still runs after an interrupted `next` where it waits. A body that no `next` started never runs. A failure of a task that has not reached the body follows the rules of a group interrupted from outside (`[task.group]`).
- A release cannot use a capability of Yield (E4016, `[effect.handler]`). A release can still reach a `yield` through an operation of another effect whose handler has the capability. While the body runs to its end, that `yield` gives its value to `next` as any other. While the generator is being closed, no `next` comes, and the `yield` waits as code that nothing continues.

### Std.Seq (`std/seq.emel`) `[api.std.seq]`

Functions on sequences. A sequence is a function that takes a capability of Yield and yields its elements through it, as the right side of `for` is (`[fn.loop]`). A function that transforms a sequence returns one, so the calls nest (`Seq.to_list(Seq.take(ticks, 30))`). In the signatures below, `Seq[A, E, R]` stands for `fn(use Yield[A, ()]) -> () fails E uses { R }`. Used with `import Std.Seq`.

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `from_list` | `from_list[A](xs: List[A]) -> Seq[A, {}, {}]` | Emela | Yields the elements of `xs` in order |
| `map` | `map[A, B, E, R](seq: Seq[A, E, R], f: fn(A) -> B fails {} uses {}) -> Seq[B, E, R]` | Emela | Yields `f(x)` for each element |
| `filter` | `filter[A, E, R](seq: Seq[A, E, R], keep: fn(A) -> Bool fails {} uses {}) -> Seq[A, E, R]` | Emela | Yields the elements for which `keep` is True |
| `take` | `take[A, E, R](seq: Seq[A, E, R], n: Int) -> Seq[A, E, R]` | Emela | Yields the first `n` elements, and then closes `seq`. When `n` is 0 or less, yields nothing and does not start `seq` |
| `scan` | `scan[A, S, E, R](seq: Seq[A, E, R], init: S, f: fn(S, A) -> S fails {} uses {}) -> Seq[(S, A), E, R]` | Emela | Yields the accumulated value after each element, with the element (`(f(acc, x), x)`) |
| `to_list` | `to_list[A, E, R](seq: Seq[A, E, R]) -> List[A] fails E uses { R }` | Emela | The elements in order |
| `find` | `find[A, E, R](seq: Seq[A, E, R], matches: fn(A) -> Bool) -> Option[A] fails E uses { R }` | Emela | The first element for which `matches` is True. Closes `seq` there |
| `fold` | `fold[A, S, E, R](seq: Seq[A, E, R], init: S, f: fn(S, A) -> S) -> S fails E uses { R }` | Emela | Folds from the front |

- The functions passed as `f`, `keep` and `matches` are pure. A transformation that uses effects is written as a `for` that yields.

### Std.Http (`std/http.emel`, `std/http.mjs`) `[api.std.http]`

The client effect, its errors, and the entry adapter for HTTP services. Requests and responses are in `[api.std.http.request]` and `[api.std.http.response]`. Requests and responses are values, and the functions on top of send can be tested without a handler.

| Declaration | Contents | Description |
|---|---|---|
| `InvalidUrl` | `error InvalidUrl(url: String)` | Cannot be read as a URL. Also for schemes other than `http:` and `https:` |
| `ConnectionFailed` | `error ConnectionFailed(url: String, message: String)` | No response could be received (name resolution, connection, TLS, exceeding the redirect limit). The cause is in `message` |
| `ResponseNotText` | `error ResponseNotText(url: String)` | The response body cannot be read as UTF-8 |
| `Http` | `effect Http { suspend fn send(request: Request) -> Response fails InvalidUrl \| ConnectionFailed \| ResponseNotText }` | Sends a request. 4xx and 5xx are not failures |
| `get` | `get(url: String) -> Response fails ... uses { Http }` | Sends a GET |
| `post` | `post(url: String, body: String) -> Response fails ... uses { Http }` | Sends a POST with a body |
| `SystemHttp` | `handler SystemHttp: Http` | JS `fetch`. Follows redirects and does not store cookies. Requires Async and `Io` |
| `TestServer` | `type TestServer(respond: fn(Request, Int) -> Option[Response], sent: List[Request])` | The counterpart of TestHttp. `respond` takes a request and its count (from 0) |
| `TestHttp` | `handler TestHttp: Http` | The state is `State[TestServer]`. Appends the request to `sent` and resumes immediately with the response from `respond`. `None` means ConnectionFailed |
| `Incoming` | `@external type Incoming` | The request as the host handed it over. Used only when writing an export by hand |
| `Outgoing` | `@external type Outgoing` | The response for the host to send |
| `serve` | `serve[E, F](app: fn(Request) -> Response fails E uses { Spawn[F, { Async }], Async, ProcessHost }, incoming: Incoming) -> Outgoing uses { Async, ProcessHost }` | An entry adapter (`[ext.entry]`). `@entry(Http.serve)` makes the fn the entry of an HTTP service (`[lib.http-service]`) |

- `request`, `add_header`, `header`, `headers`, `encode_query`, `require_ok`, and `response` remain for one minor version with `@deprecated`, pointing to their new places (`Request.new`, `Request.add_header`, `Response.header`, `Response.header_values`, `Request.encode_query`, `Response.require_ok`, `Response.new`).
- The message of ConnectionFailed is the text of the host's exception. If cause information is available, the cause's code and text, joined by a space, are appended after `: ` (`fetch failed: ECONNREFUSED connect ECONNREFUSED 127.0.0.1:1234`). The text depends on the host.
- A failure while reading the response body is also ConnectionFailed.
- The default content-type (`text/plain;charset=UTF-8`) is added only when a body is sent. It is not added to GET and HEAD, which are sent without a body.
- The `set-cookie` pairs of a response stay in the order received.
- Up to 20 redirects are followed; exceeding that is ConnectionFailed. The proxy environment variables are not read by default. When a proxy is enabled by host-side configuration (`NODE_USE_ENV_PROXY` in Node), that setting is followed.
- TestHttp appends the request to the end of `sent` and then calls `respond`. The count passed to `respond` is the length of `sent` before the append. When `respond` returns None, the message of ConnectionFailed is `TestServer returned no response`.

impl (`[trait.derive]`): InvalidUrl, ConnectionFailed, and ResponseNotText have `derive Show` (their contents are shown when they reach main or a test; `[dyn.error]`).

```emel
import Std.Http.{Http, TestServer, TestHttp}
import Std.Http.Response
import Std.State.{State}

@test
fn fetches() {
  server = TestServer(respond: |req, n| Some(Response.new(200, "ok")), sent: [])
  with State(server), TestHttp {
    res = Http.get("https://example.com")
    assert res.body == "ok"
    after <- State[TestServer]
    assert List.length(after.get().sent) == 1
  }
}
```

### Std.Http.Request (`std/http/request.emel`) `[api.std.http.request]`

| Declaration | Contents | Description |
|---|---|---|
| `Method` | `enum Method { Get, Head, Post, Put, Patch, Delete, Options }` | The methods that can be sent. Moved from `Std.Http` |
| `Request` | `type Request(method: Method, url: String, headers: List[(String, String)], body: String)` | A request. Headers are sent in the order written. The body is sent as UTF-8. Moved from `Std.Http` |
| `new` | `new(method: Method, url: String) -> Request` | A request with no headers and no body. Formerly `Http.request` |
| `add_header` | `add_header(req: Request, name: String, value: String) -> Request` | Appends a header at the end |
| `header` | `header(req: Request, name: String) -> Option[String]` | The first value whose name matches. Case-insensitive (ASCII) |
| `header_values` | `header_values(req: Request, name: String) -> List[String]` | All values whose name matches. Formerly `headers`, renamed because the field `headers` has the same name (E3109) |
| `path` | `path(req: Request) -> String` | The path of `url`, without the query, as written (not decoded). `/` if empty |
| `segments` | `segments(req: Request) -> List[String]` | The path split at `/`, without empty segments, each percent-decoded. A segment with a malformed `%` sequence, or whose decoded bytes are not UTF-8, is kept as written |
| `query` | `query(req: Request) -> List[(String, String)]` | The part of `url` after `?`, read as `decode_query` does. Empty if there is no `?`. A pair with a malformed `%` sequence, or whose decoded bytes are not UTF-8, is kept as written |
| `encode_query` | `encode_query(pairs: List[(String, String)]) -> String` | A query that percent-encodes each name and value and joins the `name=value` pairs with `&` (`q=%E6%9D%B1&page=2`). The characters that are not escaped are in the Http item of `[lib.layers]`. Moved from `Std.Http` |
| `decode_query` | `decode_query(s: String) -> List[(String, String)] fails ParseError` | The inverse of `encode_query`. Splits at `&`, splits each pair at the first `=` (a pair without `=` has an empty value), replaces each `+` in the name and the value with a space, and then percent-decodes them. A malformed `%` sequence, or decoded bytes that are not UTF-8, fail with ParseError |

impl (`[trait.derive]`): Method and Request have `derive Eq, Show`.

### Std.Http.Response (`std/http/response.emel`) `[api.std.http.response]`

| Declaration | Contents | Description |
|---|---|---|
| `Response` | `type Response(status: Int, headers: List[(String, String)], body: String)` | A response. The headers of a response received by `send` have lowercase names sorted by name, and values with the same name are joined with `, ` (only `set-cookie` is kept one per pair). Moved from `Std.Http` |
| `UnexpectedStatus` | `error UnexpectedStatus(status: Int, body: String)` | Not 2xx in `require_ok`. Moved from `Std.Http` |
| `new` | `new(status: Int, body: String) -> Response` | A response without headers. Formerly `Http.response` |
| `add_header` | `add_header(res: Response, name: String, value: String) -> Response` | Appends a header at the end |
| `header` | `header(res: Response, name: String) -> Option[String]` | The first value whose name matches. Case-insensitive (ASCII). Moved from `Std.Http` |
| `header_values` | `header_values(res: Response, name: String) -> List[String]` | All values whose name matches. Moved from `Std.Http`. Formerly `headers`, renamed because the field `headers` has the same name (E3109) |
| `require_ok` | `require_ok(res: Response) -> Response fails UnexpectedStatus` | Fails on anything other than 2xx. Moved from `Std.Http` |

impl (`[trait.derive]`): Response has `derive Eq, Show`, and UnexpectedStatus has `derive Show`.

### Std.Tcp (`std/tcp.emel`, `std/tcp.mjs`, `std/tcp.c`) `[api.std.tcp]`

The platform layer (`[lib.layers]`). A TCP client: it opens connections, reads and writes bytes on them, and upgrades them to TLS.

| Declaration | Contents | Description |
|---|---|---|
| `Connection` | `opaque type Connection` | An open connection, or one that was closed |
| `HostNotFound` | `error HostNotFound(host: String)` | The name could not be resolved |
| `ConnectionRefused` | `error ConnectionRefused(host: String, port: Int)` | Nothing accepted the connection |
| `ConnectionClosed` | `error ConnectionClosed` | The connection was closed by `close`, by the release of the handler, or by the peer resetting it, or the peer finished sending before `read_exact` got its bytes |
| `TlsFailure` | `error TlsFailure(message: String)` | The TLS handshake failed, including a certificate that could not be verified. The reason is in `message` |
| `TcpFailure` | `error TcpFailure(message: String)` | Any other failure of the host. The reason is in `message` |
| `Roots` | `enum Roots { SystemRoots, Pem(text: String) }` | The certificates trusted as roots |
| `Verify` | `enum Verify { Full(roots: Roots), ChainOnly(roots: Roots), NoVerification }` | How much of the peer's certificate `upgrade_tls` checks |
| `VERIFY_FULL` | `const VERIFY_FULL = Full(roots: SystemRoots)` | The usual check |
| `Tcp` | `effect Tcp` | `connect`, `read`, `write`, `upgrade_tls` and `close`, below |
| `read_exact` | `fn read_exact(conn: Connection, n: Int) -> Bytes fails ConnectionClosed \| TcpFailure uses { Tcp }` | Exactly `n` bytes, below |
| `SystemTcp` | `handler SystemTcp: Tcp` | `node:net` and `node:tls` on JS, POSIX sockets on native, `wasi:sockets@0.3.0` on WASM. Requires Async, `Io` and ProcessHost. Bundled in `Process` (`[api.std.process]`) |

```emel
pub effect Tcp {
  suspend fn connect(host: String, port: Int) -> Connection
    fails HostNotFound | ConnectionRefused | TcpFailure
  suspend fn read(conn: Connection, max: Int) -> Option[Bytes] fails ConnectionClosed | TcpFailure
  suspend fn write(conn: Connection, data: Bytes) -> () fails ConnectionClosed | TcpFailure
  suspend fn upgrade_tls(conn: Connection, server_name: String, verify: Verify) -> ()
    fails ConnectionClosed | TlsFailure | TcpFailure
  suspend fn close(conn: Connection) -> ()
}

pub fn read_exact(conn: Connection, n: Int) -> Bytes fails ConnectionClosed | TcpFailure uses { Tcp }
```

- `connect` resolves `host`, which is a name or an IP address written as a string, and connects to `port`. A `port` outside 1 to 65535 fails with TcpFailure.
- `read` returns `Some` of at least 1 and at most `max` bytes, as many as have arrived. After the peer has finished sending and closed its side, it returns `None`. A `max` less than 1 is a defect (``Tcp.read was given max <max>, which is less than 1``).
- `read_exact` calls `read` until it has exactly `n` bytes, and returns them. When `read` returns `None` before that, it fails with ConnectionClosed. An `n` of 0 returns the empty Bytes without reading, and a negative `n` is a defect (``Tcp.read_exact was given n <n>, which is negative``). It is a function on top of `read`, not an operation, so a handler does not implement it.
- `write` returns after all of `data` has been handed to the host.
- `upgrade_tls` performs a TLS handshake on the connection, as the client, and turns the same `Connection` into a TLS connection: `read` and `write` after it go through TLS. `server_name` is sent as the server name indication. `verify` chooses how the certificate of the peer is checked: `Full(roots:)` verifies its chain up to `roots` and checks that it is for `server_name`; `ChainOnly(roots:)` verifies the chain only; `NoVerification` checks nothing, so the connection is encrypted but the peer is not authenticated. `roots` is `SystemRoots`, the roots that the host trusts (on WASM, the roots bundled with emela, `[target.wasm.external]`), or `Pem(text:)`, one or more CA certificates in PEM, which are then the only roots trusted. `VERIFY_FULL` is `Full(roots: SystemRoots)`.
- When the handshake or the verification fails, or `text` of `Pem` is not one or more certificates in PEM, `upgrade_tls` fails with TlsFailure and the connection is closed.
- If, when `upgrade_tls` is called, the handler holds bytes that have arrived on the connection and that `read` has not returned, it does not start the handshake: it fails with TlsFailure and the connection is closed. A server sends no TLS bytes before the client's first handshake message, so such bytes cannot be part of the handshake.
- Upgrading a TLS connection is a defect (``Tcp.upgrade_tls was given a connection that is already TLS``), and so is upgrading a connection while a `read` or a `write` on it is waiting (``Tcp.upgrade_tls was given a connection that is being read or written``).
- `close` closes the connection. Closing a closed connection does nothing. `read` and `write` on a closed connection fail with ConnectionClosed, as they do after the peer has reset the connection.
- There is no timeout. Write it with `Task.timeout` (`[task.combinators]`). When a fiber waiting in `connect`, `read`, `write` or `upgrade_tls` is interrupted, the wait is abandoned (`[ext.call]`, `[ext.c-host]`). The connection stays open.
- The release of `SystemTcp` closes the connections it opened that are still open. A connection can be used only inside the with of the handler that opened it. Passing a connection to an operation, `close` included, after that with has ended, or passing it to another handler than the one that opened it, is a defect (``a connection was used outside the with of the handler that opened it``).
- Two concurrent `read`s on the same connection, or two concurrent `write`s, are a defect (``two reads of a connection ran at once``, ``two writes of a connection ran at once``). A `read` and a `write` on the same connection MAY run concurrently.
- Tcp is not Immediate (`[type.effect-bound]`), so it cannot be used inside the callback of an external function.
- `SystemTcp` requires the host kind ProcessHost (`[effect.host-kind]`): a page of a web browser has no TCP. It uses `node:net` and `node:tls` on JS. On native it resolves names with `getaddrinfo` on another thread and waits on non-blocking sockets with `em_on_readable` and `em_on_writable` (`[ext.c-host]`). On WASM it uses `wasi:sockets@0.3.0`, and performs TLS inside the component (`[target.wasm.external]`). `upgrade_tls` has no native implementation yet, and calling it on native is a compile error (E5001).

impl (`[trait.derive]`): Every error has `derive Show` (their contents are shown when they reach main or a test; `[dyn.error]`).

### Std.Command (`std/command.emel`, `std/command.mjs`, `std/command.c`) `[api.std.command]`

The platform layer and the test layer (`[lib.layers]`). Runs another program and waits until it ends.

| Declaration | Contents | Description |
|---|---|---|
| `Request` | `opaque type Request` | The program to run and how. Its contents are the program, its arguments, the directory, the environment, the standard input and `max_output` |
| `ExitStatus` | `enum ExitStatus { Exited(code: Int), Signaled(signal: Int) }` | How the program ended. `signal` is the number of the signal on the system that ran the program, which differs between systems (SIGUSR1 is 10 on Linux and 30 on macOS) |
| `Output` | `type Output(status: ExitStatus, stdout: Bytes, stderr: Bytes)` | How the program ended and what it wrote |
| `ProgramNotFound` | `error ProgramNotFound(program: String)` | No program of that name |
| `OutputTooLarge` | `error OutputTooLarge(program: String, limit: Int)` | The program wrote more than `max_output` bytes |
| `CommandFailure` | `error CommandFailure(program: String, message: String)` | The program could not be started or waited for. `message` is given below |
| `UnexpectedExit` | `error UnexpectedExit(program: String, status: ExitStatus, stderr: String)` | The program did not end with exit code 0, in `run_success`. `stderr` is its standard error decoded as UTF-8 |
| `Command` | `effect Command` | Runs programs and waits for them |
| `new`, `with_args`, `in_dir`, `with_env`, `without_env`, `clear_env`, `with_stdin`, `with_max_output` | | Make and change a Request |
| `program`, `args`, `dir` | | Read a Request |
| `success` | | Whether `status` is `Exited(code: 0)` |
| `run_success` | | `run`, and UnexpectedExit when the program did not succeed |
| `SystemCommand` | `handler SystemCommand: Command` | `node:child_process` on JS, `posix_spawn` on native. Requires Async, `Io` and ProcessHost. Bundled in `Process` (`[api.std.process]`) |
| `Answer` | `enum Answer { Ran(output: Output), NotFound, TooLarge, CannotStart(message: String) }` | What TestCommand does for a request: return `output`, or fail with ProgramNotFound, OutputTooLarge or CommandFailure |
| `CommandScript` | `type CommandScript(respond: fn(Request, Int) -> Option[Answer], received: List[Request])` | The state of TestCommand. `respond` takes a request and its count (from 0) |
| `TestCommand` | `handler TestCommand: Command` | Requires `State[CommandScript]` |

```emel
pub effect Command {
  suspend fn run(request: Request) -> Output
    fails ProgramNotFound | OutputTooLarge | CommandFailure
}

pub fn new(program: String, args: List[String]) -> Request
pub fn with_args(request: Request, args: List[String]) -> Request
pub fn in_dir(request: Request, dir: String) -> Request
pub fn with_env(request: Request, name: String, value: String) -> Request
pub fn without_env(request: Request, name: String) -> Request
pub fn clear_env(request: Request) -> Request
pub fn with_stdin(request: Request, input: Bytes) -> Request
pub fn with_max_output(request: Request, bytes: Int) -> Request

pub fn program(request: Request) -> String
pub fn args(request: Request) -> List[String]
pub fn dir(request: Request) -> Option[String]

pub fn success(output: Output) -> Bool
pub fn run_success(request: Request) -> Output
  fails UnexpectedExit | ProgramNotFound | OutputTooLarge | CommandFailure
  uses { Command }
```

- `run` starts `program`, and returns after it has ended and its standard output and standard error are closed. An exit code other than 0 is not a failure: it is in `status`.
- `run_success` calls `run` with `request`. When `success` of the output is false, it fails with UnexpectedExit, which has the program, the status and the standard error. The standard error is decoded as UTF-8, with each maximal invalid subsequence replaced by U+FFFD. Otherwise it returns the output.
- No shell is involved. Each element of `args` is one argument of the program, as it is.
- A Request is made with `new` and changed with the other functions. `new` gives the program the directory and the environment of this process, an empty standard input, and a `max_output` of 67108864 (64 MiB).
- `with_args` replaces the arguments and keeps the rest of the request.
- `in_dir` runs the program in the directory `dir`. `dir` is the directory given by the last `in_dir`, and None without one.
- `with_env` and `without_env` add a change to the environment. The changes are applied in order. `clear_env` starts from an empty environment and drops the changes made so far.
- Two Requests are equal when their contents are equal. The changes to the environment are equal when both or neither start from an empty environment, and the last change to each name is the same. The order of changes to different names does not matter.
- `with_stdin` writes `input` to the standard input of the program and then closes it. It is not a failure when the program ends before it has read all of it. The standard input of this process is never given to the program.
- `with_max_output` with `bytes` less than 1 is a defect (``Command.with_max_output was given <bytes>, which is less than 1``).
- A `program` without `/` is looked up in the PATH of the environment given to the program, in the order of its entries. A file that is a directory, or that this process may not execute, is passed over. When that environment has no PATH, no directory is searched. An empty entry of PATH is passed over. With `/` it is the path of the file. Relative paths, in `program` and in PATH, are resolved from the directory the program runs in. When there is no such file, `run` fails with ProgramNotFound. A path with `/` that names a directory, or a file that cannot be executed, is CommandFailure.
- `run` fails with CommandFailure when the program cannot be started for another reason (a directory that does not exist, no permission). Its `message` is then the text of the host.
- The `run` of `SystemCommand` fails with CommandFailure without starting anything in the cases below, with the `message` given, on every target. When more than one case holds, the message is that of the first in the table:

  | Case | `message` |
  |---|---|
  | `program` is empty | `the program is empty` |
  | A string of the request contains U+0000 | `a string of the request contains U+0000` |
  | The name of an environment variable is empty or contains `=` | ``the name of an environment variable is empty or contains `=` `` |
  | This process runs on Windows, or on a JS host without `node:child_process` | `running a program is not supported on this platform` |
- When the program has written more than `max_output` bytes to its standard output, or to its standard error, it is stopped and `run` fails with OutputTooLarge. What it wrote is dropped.
- The program runs in a session and a process group of its own, which the programs it starts belong to unless they leave them. It has no controlling terminal, so opening the terminal fails in it. To stop the program is to send SIGTERM to the group, and SIGKILL if something of the group is left after an implementation-defined time, and to wait until all of it has ended. SIGKILL does not end a process that waits inside the kernel before that wait is over, so the wait MAY have a limit when a signal ends this process or the launch ends (below).
- When the fiber waiting in `run` is interrupted, the program is stopped, and the interruption goes on after that (`[task.interrupt]`). There is no timeout: write it with `Task.timeout` (`[task.combinators]`). Several `run`s MAY wait at the same time.
- When SIGINT, SIGTERM or SIGHUP ends this process, every program that `SystemCommand` is running is stopped first, and then the process ends by that signal. No fiber of this program runs in between. A signal that the process ignores stops nothing.
- In that case, and when the launch ends while a program is being stopped, `SystemCommand` MAY stop waiting for the program an implementation-defined time after it has sent SIGKILL. When the fiber waiting in `run` is interrupted, it MUST NOT: the interruption goes on only after all of the program has ended.
- Command is not Immediate (`[type.effect-bound]`), so it cannot be used inside the callback of an external function.
- `SystemCommand` requires the host kind ProcessHost (`[effect.host-kind]`). It is not available on WASM (`[target.wasm.external]`). On Windows, and on a JS host without `node:child_process`, its `run` fails with CommandFailure without starting anything (above).
- `SystemCommand` has no state. Its init and release call no external function, so a `with` that names it, or `Process`, reaches no external function of it until `run` is called (`[ext.decl]`).
- The `run` of `TestCommand` appends the request to the end of `received` and then calls `respond` with the request and the length of `received` before the append. It resumes at once: with `output` for `Ran`, and with ProgramNotFound, OutputTooLarge (with the `max_output` of the request as `limit`) or CommandFailure (with `message`) for `NotFound`, `TooLarge` and `CannotStart`. The `program` of each error is that of the request. When `respond` returns None, it is a defect (``TestCommand has no answer for `<command>` ``), where `<command>` is the program followed by the arguments, each word written as in the line ``running `<command>` `` of `[cmd.build]`. It does not check the request for the cases of the table above: only `respond` decides the result. It behaves the same on every platform, Windows included.

impl (`[trait.derive]`): `Request`, `ExitStatus`, `Output` and `Answer` have `derive Eq, Show`. Every error has `derive Show`. What Show writes for a `Request` is not specified, and MAY change when a field is added to it.

### Std.FileSystem (`std/file_system.emel`, `std/file_system.mjs`, `std/file_system.c`) `[api.std.file-system]`

The platform layer and the test layer (`[lib.layers]`). Handles only text (UTF-8). All operations are `suspend fn`. Paths stay as String and are not normalized.

| Declaration | Contents | Description |
|---|---|---|
| error | `FileNotFound(path)`, `FileAccessDenied(path)`, `NotADirectory(path)`, `IsADirectory(path)`, `DirectoryNotEmpty(path)`, `InvalidText(path)`, `FileSystemFailure(path, message)` | One error per kind. Each operation lists in `fails` only the ones it can raise |
| `read_text` | `suspend fn read_text(path: String) -> String fails FileNotFound \| FileAccessDenied \| IsADirectory \| InvalidText \| FileSystemFailure` | InvalidText if the file cannot be read as UTF-8 (no replacement characters; a leading BOM is kept) |
| `write_text` | `suspend fn write_text(path: String, text: String) -> () fails FileNotFound \| FileAccessDenied \| IsADirectory \| FileSystemFailure` | Creates or overwrites. FileNotFound if the parent directory does not exist |
| `append_text` | `suspend fn append_text(path: String, text: String) -> ()` (`fails` is the same as write_text) | Creates the file if it does not exist |
| `exists` | `suspend fn exists(path: String) -> Bool` | Does not fail. False if the path is not visible |
| `is_directory` | `suspend fn is_directory(path: String) -> Bool` | Does not fail |
| `list_directory` | `suspend fn list_directory(path: String) -> List[String] fails FileNotFound \| FileAccessDenied \| NotADirectory \| FileSystemFailure` | Only the names, sorted by name (lexicographic order of code points) |
| `create_directory` | `suspend fn create_directory(path: String) -> () fails FileAccessDenied \| NotADirectory \| FileSystemFailure` | Also creates the parents. Does nothing if the directory already exists. NotADirectory if a file is at that path or along the way |
| `remove` | `suspend fn remove(path: String) -> () fails FileNotFound \| FileAccessDenied \| DirectoryNotEmpty \| FileSystemFailure` | Deletes a file or an empty directory |
| `SystemFileSystem` | `handler SystemFileSystem: FileSystem` | `node:fs/promises` on JS. On native, it calls the POSIX functions synchronously inside an external function and completes immediately (other fibers are also stopped during reads and writes). Has no state |
| `TestFiles` | `type TestFiles(files: List[(String, String)], directories: List[String])` | The state of TestFileSystem. files is in path order. The ancestors of files and directories are also treated as directories |
| `TestFileSystem` | `handler TestFileSystem: FileSystem` | Kept in `State[TestFiles]` and resumes immediately. Errors follow the same rules as SystemFileSystem. Does not raise FileAccessDenied, InvalidText, or FileSystemFailure |

- The System handler requires the host kind `ProcessHost` (`[effect.host-kind]`).
- SystemFileSystem maps host errors as follows. ENOENT and ENOTDIR are FileNotFound, EACCES and EPERM are FileAccessDenied, and everything else is FileSystemFailure (message is the host's text). However, EISDIR in read_text, write_text, and append_text is IsADirectory; ENOTDIR in list_directory is NotADirectory; ENOTDIR and EEXIST in create_directory are NotADirectory; and ENOTEMPTY and EEXIST in remove are DirectoryNotEmpty.
- exists and is_directory look at the target that a symbolic link points to. remove does not follow symbolic links and deletes the link itself.
- An operation of FileSystem is not canceled partway when the waiting fiber is interrupted.
- On the native target, SystemFileSystem fails with FileSystemFailure when it reads a file that contains U+0000 (it cannot be passed as a C string). The message of FileSystemFailure has the form `EIO: Input/output error, open 'a.txt'`. The descriptive text is that of the C library of the OS, and MAY differ between operating systems.
- TestFileSystem compares paths as strings (`a/b` and `./a/b` are different paths). The paths treated as directories are the paths in directories and the ancestors (following Path.parent) of the paths in files or directories. `/` is always a directory. A path with no parent (`a.txt`) can be written regardless of a parent.
- create_directory of TestFileSystem adds to directories the ancestors that are not yet directories and the path itself. If the path is already a directory, the state does not change. remove adds the ancestors of the removed path to directories. A directory that existed only as an ancestor of files remains after its last file is removed. directories is also kept in path order.
- In TestFileSystem, a path that has a file among its ancestors is FileNotFound in read_text, write_text, append_text, and remove, and NotADirectory in list_directory and create_directory.

impl (`[trait.derive]`): TestFiles has `derive Eq, Show`. Every error has `derive Show` (their contents are shown when they reach main or a test; `[dyn.error]`).

```emel
import Std.FileSystem.{FileSystem, FileNotFound}

fn show(path: String) {
  fs <- FileSystem
  fs.read_text(path) escape {
    FileNotFound(..) -> ""
  }
}
```

### Std.Path (`std/path.emel`) `[api.std.path]`

The value layer (`[lib.layers]`). Pure functions that build path strings. Only `/` is a separator, on every platform; `\` is an ordinary character (`parent("a\\b.txt")` is `None`). No normalization. A trailing `/` is ignored.

| Function | Signature | Implementation | Description |
|---|---|---|---|
| `join` | `join(a: String, b: String) -> String` | Emela | Joins with one `/` in between. `b` if `b` starts with `/`. If one is empty, the other |
| `parent` | `parent(path: String) -> Option[String]` | Emela | The path without its last segment. `parent("/a")` is `Some("/")`. `None` for a single segment, `/`, or empty |
| `file_name` | `file_name(path: String) -> Option[String]` | Emela | The last segment. `None` for `/`, empty, and paths that end in `.` or `..` |
| `extension` | `extension(path: String) -> Option[String]` | Emela | The part of the file name after the last `.`. `None` if there is no `.`, if the only `.` is the leading one (`.bashrc`), or if the name ends in `.` |

- A segment is a non-empty part after splitting at `/`. Repeated `/` are also ignored (`Path.parent("a//b/")` is `Some("a")`).
- If `a` ends in `/`, `join(a, b)` joins without adding `/`.

### Std.Platform (`std/platform.emel`) `[api.std.platform]`

| Declaration | Contents | Description |
|---|---|---|
| `Platform` | `layer Platform { SystemConsole, SystemClock, SystemRandom, SystemHttp }` | The System handlers that every host has. Requires no host kind. To replace some of them, list the replacements after it, as in `with Platform(), TestClock { ... }` |

- The order of the list has no meaning (`[effect.layer]`). SystemClock and SystemHttp require Async, so Async remains in the R of `with Platform() { ... }`. Every handler of the layer requires `Io` (`[effect.host-access]`), so `Io` remains too. In main and test functions, the runtime provides both.

```emel
import Std.Platform.{Platform}
import Std.Console.{Console}

fn main() {
  with Platform() {
    console <- Console
    console.print_line("hi")
  }
}
```

## Examples of test handlers `[api.test-handlers]`

```emel
import Std.Clock.{Clock, TestClock}
import Std.Console.{TestConsole}
import Std.Instant.{Instant}
import Std.State.{State}

@test
fn greets() {
  with State([]), TestConsole {
    greet(1)
    lines <- State[List[String]]
    assert lines.get() == ["Hello, 1!"]
  }
}

@test
fn waits() {
  with State(Instant.from_unix_milliseconds(0)), TestClock {
    clock <- Clock
    clock.sleep(1000)
    time <- State[Instant]
    assert Instant.to_unix_milliseconds(time.get()) == 1000
  }
}
```
