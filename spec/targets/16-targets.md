# 16. Targets `[target]`

The same program MUST give the same observable results on every target, except for a native executable built with some flags of `EMELA_CC_ARGS` (`[target.native.cc]`) or of a build tool (`[cmd.compiler]`). To make this possible, the meaning of numbers and strings is defined independently of the targets.

There are three targets: JS, WASM and native. JS and WASM are Tier 1, and native is Tier 2. A Tier 2 target has the same meaning as Tier 1, meets every rule in this chapter, and passes the same test suite. However, new features MAY arrive later than on Tier 1.

The compiler is released for macOS on arm64, Linux on x86_64 with glibc, and Windows on x86_64 (from 0.28). On each of them, every command (Appendix B), the JS target and the WASM target are supported and tested.

The native target makes an executable for the machine that builds it, by emitting C and compiling it with the C compiler and the C library of that machine (`[target.native]`). The native target supports macOS on arm64 and Linux on x86_64 with glibc, on which it is tested. On another POSIX system the native target MAY work, and it is not tested. The native target is not supported on Windows (18.1 #39). The constructs that the native target does not support yet are in `[target.native.unsupported]`, and using them is a compile error. The observable behavior of each target is in `[target.js]`, `[target.wasm]` and `[target.native]`.

The JS target assumes a host that runs on a server: Node 22 or later, or Bun 1.4.3 or later. Browsers are not a target. The platform handlers (15.2) do not specify how they behave in a browser.

## 16.1 Numbers `[target.number]`

| Item | Rule |
|---|---|
| Range of Int | -2,147,483,648 to 2,147,483,647 |
| Range of Int64 | -2^63 to 2^63 - 1 |
| Range of UInt8, UInt and UInt64 | 0 to 2^8 - 1, 0 to 2^32 - 1, and 0 to 2^64 - 1 |
| Integer overflow | Wraps around in two's complement, and modulo 2^n for the unsigned types of width n. Not a defect |
| Integer division | Truncates toward zero. The sign of the remainder follows the dividend. Division of the unsigned types is unsigned |
| Integer division by zero | defect |
| Float | IEEE 754 binary64. Division by zero gives infinity or NaN as IEEE specifies. `%` is fmod (sign of the dividend) |
| Type conversion | Never implicit. Written explicitly with functions such as `Int64.from_int` |
| Conversion from Float to Int | Written explicitly with `Float.floor`, `ceil`, `round` and `truncate`. If the result is out of the range of Int, or is `NaN` or ±`Infinity`, it is a defect (no wrapping, no saturation). `Float.round` rounds 0.5 away from 0 (`2.5` gives 3, `-2.5` gives -3) |
| Conversion from Int64 to Int | `Int64.to_int` wraps around to the low 32 bits |

To detect overflow, use functions such as `Int.checked_add`. Dividing the minimum value by -1 (`-2147483648 / -1`) also overflows and wraps around.

`Float.compare`, and `min` and `max` of Int, Int64, UInt8, UInt, UInt64 and Float, compare by a total order. For Float, this order differs from the operator `<`. `Float.compare` treats NaN as the largest value, two NaNs as Equal, and `0.0` and `-0.0` as Equal. `min` and `max` choose by this order, and return the first argument when the values are equal. Because NaN is the largest value, `Float.min` returns the other argument when exactly one is NaN (`Float.min(NaN, 1.0)` is `1.0`), and `Float.max` returns NaN (`Float.max(NaN, 1.0)` is NaN). `abs` wraps around at the minimum value and returns the minimum value.

To detect overflow of subtraction, use functions such as `Int.checked_sub` and `UInt.checked_sub` (`UInt.checked_sub(1, 2)` is `None`).

## 16.2 Strings `[target.string]`

- A String is a sequence of Unicode scalar values (code points other than surrogates), and its internal encoding cannot be observed. A String never contains a surrogate or an invalid sequence: values received from a host are normalized at the boundary (12.4, 12.5). Lengths and `String.chars` count grapheme clusters, as below.
- There is no API that takes a position as a number. Strings are traversed with functions such as `String.chars` and `String.split`.
- `String.length` returns the number of characters as seen (the number of grapheme clusters). `String.length("👍")` is 1.
- There is no character type. A single character is a String of length 1. To work with code points, use `String.code_points(s) -> List[Int]` and `String.from_code_point(n) -> Option[String]`.
- Grapheme cluster boundaries change between Unicode versions. To make JS and WASM give the same results, the Unicode version used is fixed. Which version is still open (18.1 #18).
- When the number of bytes is needed, use `String.byte_size`. It returns the number of bytes when encoded in UTF-8.
- Strings are ordered lexicographically by code point (10.6).
- `String.split(s, "")` splits at each grapheme cluster (the same as `String.chars`; `String.split("", "")` is `[]`, and `String.split("", ",")` is `[""]`).
- `String.contains`, `starts_with`, `ends_with` and `split` match on sequences of code points, and do not look at grapheme boundaries.
- `String.from_code_point(n)` returns `None` when `n` is not a Unicode scalar value (0 to 10FFFF, excluding surrogates).
- The whitespace that `String.trim` removes is the 25 characters with the Unicode White_Space property, and the table is fixed (U+FEFF and U+200B are not included).

## 16.3 Tail calls `[target.tail-call]`

Every target guarantees that a tail call to the function itself does not consume stack. Tail position is defined in 6.8. The limit on the depth of other recursion is implementation-defined.

## 16.4 Unspecified points `[target.unspecified]`

The following points are implementation-defined, and programs MUST NOT depend on them.

- The memory representation of values, and when they are freed
- How traits are implemented (dictionary passing or a copy per type)
- The result of a program that cannot obtain the memory it needs, including whether it is a defect, whether releases run, whether the failure can be observed at `Exit.attempt`, what, if anything, is written, and the exit status

## 16.5 Informative: intended implementation `[target.impl-hint]`

Informative.

| Item | JS | WASM | C |
|---|---|---|---|
| Pure functions | Ordinary functions | Ordinary functions | Ordinary functions |
| fn operations | Pass the handler as an argument and call it directly | Same | Same |
| Functions that reach a suspend fn | Converted to generators | Converted to state machines. Replaced once Stack Switching becomes available | Converted to state machines (emitted from the same low-level IR as WASM) |
| Functions with a polymorphic R (`R(f)` of `List.map`) | The original function is kept as non-suspending output, and a separate "suspending copy" (`List.map$suspend8`) is emitted for calls that pass a suspending function (specialization) | Monomorphized together with generics | Same |
| Function values | Take the evidence table as their last argument whatever their R, so a value with a smaller R is called the same way as one with a larger R, also inside a list or a tuple. A function whose R needs no table is passed as a value through an entry that takes the table and ignores it; a direct call passes no table | Same | Same |
| Async and `Io` | Have no handler value, so they are not put in the evidence table. main and test functions whose R has only them are called with no arguments | Same | Same |
| Errors | Returned as return values | Same | Same |
| defect | An exception of a dedicated class | Propagated explicitly through return values (no exceptions) | Same |
| Memory management | The host's GC | Reference counting in linear memory (Perceus style) | Reference counting (Perceus style) |
| `Array.set` (`[api.std.array]`) | Copies | Updates in place when the reference count of the argument is 1 | Same as WASM |
| Runtime | The compiler writes it to the output directory | Linked into the emitted module | Compiled as C source together with the output |
