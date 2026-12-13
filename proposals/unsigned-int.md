---
title: Unsigned integer types UInt8, UInt and UInt64
authors: [Alliana]
status: implemented
issue:
touches: [intro.experimental, data.basic, lex.literal, fn.operator, trait.builtin, ext.boundary, lib.prelude, lib.api-rules, api.int, api.int64, api.uint8, api.uint, api.uint64, api.std.dynamic, api.std.dynamic.number, api.std.shape, target.number, target.js.value, target.native, ext.c-host, diag.list]
requires: []
related: []
pr: 1021
decided: 2026-12-04
---

# Unsigned integer types UInt8, UInt and UInt64

## Summary

Add three unsigned integer types to core: `UInt8` (8 bits), `UInt` (32 bits) and `UInt64` (64 bits). Like `Int` and `Int64`, they are Prelude types with arithmetic operators, comparisons, and Eq, Ord and Show, and overflow wraps around modulo 2^n. Conversions are never implicit; they are core functions, including conversions that read the bits of a signed value as they are (`UInt.from_int_bits`). `Int` and `Int64` also get `checked_sub`, and `Int64` gets `checked_add`.

Making the elements of `Bytes` `UInt8` is a separate proposal that requires this one.

## Motivation

- There is no type for a byte. The elements of `Bytes` are `Int`s from 0 to 255, and `Bytes.from_list` returns an `Option` because an element can be out of range. A type whose values are exactly the bytes removes the check and the `Option`.
- 32-bit and 64-bit unsigned values cannot be written as they are: hashes (CRC32, FNV-1a, xxHash), the state of random number generators, and unsigned identifiers from outside (Snowflake IDs, `uint64` columns).
- The workaround is to keep the bits in an `Int` or `Int64` and read them with `shift_right_unsigned`. Bitwise operations work, but `<`, `/`, `%`, `to_string` and `parse` treat the value as signed, so they give other results for the upper half (`0x8000_0000` and above). Literals are not reinterpreted as two's complement (`[lex.literal]`), so `0xFFFF_FFFF` cannot be written as an `Int`.
- Passing `uint8_t`, `uint32_t` or `uint64_t` to and from C needs a conversion function on the C side (`[ext.boundary]`).

## Proposal

### Types

| Type | Contents | Range |
|---|---|---|
| `UInt8` | 8-bit unsigned integer | 0 to 255 |
| `UInt` | 32-bit unsigned integer | 0 to 2^32 - 1 |
| `UInt64` | 64-bit unsigned integer | 0 to 2^64 - 1 |

- All three are Prelude types (`[lib.prelude]`).
- The names pair with `Int` and `Int64`. The 32-bit type has no width in its name because `Int` is 32 bits.
- `Int8`, `Int16` and `UInt16` are not added. Without a way to store values packed, they only narrow the range of `Int`.
- `Int32` is not added as another name for `Int`, which would give one type two names.

### Literals

- An integer literal has the type the context requires if it is `Int64`, `UInt8`, `UInt` or `UInt64`, and `Int` otherwise. In inference it is a type variable constrained to one of the five integer types, and it is `Int` if still undetermined.
- The range is checked against the context type (E3004). As a `UInt8`, `0xFF` can be written and `256` cannot; as a `UInt`, `0xFFFF_FFFF` can be written.

### Operators

- `+` `-` `*` `/` `%` work on `UInt8`, `UInt` and `UInt64` (`[fn.operator]`). Both sides have the same type; there is no implicit conversion.
- `+`, `-` and `*` wrap around modulo 2^n, where n is the width (`0 - 1` is the largest value). Overflow is not a defect.
- `/` and `%` are unsigned division and remainder. Division by zero is a defect (`[target.number]`).
- `<` `<=` `>` `>=` compare unsigned values.
- Unary minus on an unsigned type is a compile error (E3003). `0 - x` is written instead.

### Traits

`UInt8`, `UInt` and `UInt64` satisfy Eq, Ord and Show (`[trait.builtin]`). Show writes the decimal digits with no suffix.

### Core functions

Each type has a module (`core/uint8.emel`, `core/uint.emel`, `core/uint64.emel`) with `to_string`, `parse`, `checked_add`, `checked_sub`, `bit_and`, `bit_or`, `bit_xor`, `bit_not`, `shift_left`, `shift_right`, `min` and `max` (`[api.uint8]`, `[api.uint]`, `[api.uint64]`).

- `parse` reads decimal digits and a leading `+`. A `-` is a `ParseError`.
- `shift_right` is a logical shift, so there is no `shift_right_unsigned`. There is no `abs`.
- `checked_sub` returns `None` when the result would be below 0 (`UInt.checked_sub(1, 2)` is `None`).
- `Int` and `Int64` also get `checked_sub`, and `Int64` gets `checked_add`, which it lacks today (`[api.int]`, `[api.int64]`).

### Conversions

As `[lib.api-rules]` requires, a conversion is placed, in both directions, in the module of the type added later. To keep the number of conversions from growing with the square of the number of types, they are placed only between neighbouring types.

| Function | Signature | Result |
|---|---|---|
| `UInt8.to_int` | `(n: UInt8) -> Int` | Total |
| `UInt8.from_int` | `(n: Int) -> Option[UInt8]` | `None` outside 0 to 255 |
| `UInt.to_int64` | `(n: UInt) -> Int64` | Total |
| `UInt.from_int64` | `(n: Int64) -> Option[UInt]` | `None` outside the range |
| `UInt64.from_uint` | `(n: UInt) -> UInt64` | Total |
| `UInt64.to_uint` | `(n: UInt64) -> Option[UInt]` | `None` outside the range |
| `UInt64.from_int64` | `(n: Int64) -> Option[UInt64]` | `None` if negative |
| `UInt64.to_int64` | `(n: UInt64) -> Option[Int64]` | `None` if 2^63 or more |

Conversions that read the bits as they are serve code that keeps unsigned values in `Int` or `Int64` (hashes ported from such code). They are total and named `*_bits`.

| Function | Signature | Result |
|---|---|---|
| `UInt8.from_int_bits` | `(n: Int) -> UInt8` | The low 8 bits |
| `UInt.from_int_bits` | `(n: Int) -> UInt` | The 32 bits read as unsigned (`-1` is the largest value) |
| `UInt.to_int_bits` | `(n: UInt) -> Int` | The 32 bits read in two's complement |
| `UInt64.from_int64_bits` | `(n: Int64) -> UInt64` | The 64 bits read as unsigned |
| `UInt64.to_int64_bits` | `(n: UInt64) -> Int64` | The 64 bits read in two's complement |

`[lib.api-rules]` gains the name pattern `from_*_bits` / `to_*_bits`. `UInt8.to_int` is total, so there is no `UInt8.to_int_bits`.

### Targets and external functions

| Type | JS | C |
|---|---|---|
| `UInt8` | number (0 to 255) | `uint8_t` |
| `UInt` | number (0 to 2^32 - 1) | `uint32_t` |
| `UInt64` | bigint (0 to 2^64 - 1) | `uint64_t` |

The three types are boundary types of external functions (`[ext.boundary]`, `[target.js.value]`). A value from JS outside the range of the type, or not an integer, is a defect.

### Std.Dynamic and Std.Shape

- The three types have Encode, Decode and Shaped.
- Encode writes a `Number`. `Number` has no limit on its digits, so the largest `UInt64` is written exactly, also by Std.Json.
- Decode reads a `Number`; a number that is not an integer or is out of range is a `DecodeError`. Std.Dynamic gains the readers `uint8`, `uint` and `uint64`.
- `Std.Dynamic.Number` gains `from_uint8`, `from_uint`, `from_uint64` (exact) and `to_uint8`, `to_uint`, `to_uint64` (`fails OutOfRange`).
- `Shape` gains the variants `UInt8`, `UInt` and `UInt64`, as `Int64` has its own variant.

## Diagnostics

- [x] No new code. A literal out of range stays E3004.
- [x] E3003 also covers unary minus on an unsigned type (``unary minus cannot be applied to `UInt` ``). Where an integer is required, the message lists the five types (``expected an integer (`Int`, `Int64`, `UInt8`, `UInt` or `UInt64`), found `Float` ``).

## Compatibility

- Existing programs keep their meaning. An integer literal whose type is not determined is still `Int`.
- `Shape` gains variants, so code that matches `Shape` exhaustively stops compiling. The change lands in a minor release.
- Until then, the types land in 0.29.2 as the experimental feature `unsigned-int` (`[intro.experimental]`), and become stable in 0.30.0. A module whose Pome does not enable the feature does not find the names it declares: the Prelude types, the core modules `UInt8`, `UInt` and `UInt64`, the functions of std for them, and the variants of `Shape`. Its matches on `Shape` do not count those variants, so no program that compiles now stops compiling. Only the names are hidden: a value of these types from a Pome that enables the feature is typed and passed as usual (`[data.basic]`).
- On the native target, an external `suspend fn` that returns one of the types completes with `em_complete_uint8`, `em_complete_uint` or `em_complete_uint64` (`[ext.c-host]`, #1026).
- A type a module declares with the name `UInt8`, `UInt` or `UInt64` hides the Prelude type, as it does for the existing Prelude types.

## Implementation

- Type checking: widen the candidates of a literal's type variable to five types, and add the three types to the operand types of arithmetic operators.
- JS: normalise `UInt` after each operation with `>>> 0` (`Math.imul(a, b) >>> 0` for `*`), `UInt8` with `& 0xFF`, and `UInt64` with `BigInt.asUintN(64, ...)`. Comparisons need no change.
- WASM: `UInt8` and `UInt` are i32 and `UInt64` is i64; division, remainder, comparison and `shift_right` use the unsigned instructions (`i32.div_u`, `i32.lt_u`, ...), and `UInt8` is masked with `& 0xFF` after arithmetic.
- Native: the C unsigned integer types. Unsigned arithmetic in C wraps around modulo 2^n and has no undefined behaviour.

## Alternatives

- Keep the bits in `Int` and `Int64`, and add functions that compare, divide and print them as unsigned (`Int.unsigned_compare`). Whether a value is meant as signed or unsigned would not appear in its type, so type checking could not catch a mix-up.
- Add `Int8`, `Int16` and `UInt16` too. Without packed storage (an `Array` specialised by its element type), they only narrow the range. They can be added by a later proposal when such storage exists.
- Make overflow of the unsigned types a defect. `Int` and `Int64` wrap around, so the operators would mean different things for different integer types. `checked_add` and `checked_sub` detect overflow when it matters.

## Prior art

- Rust: `u8`, `u16`, `u32`, `u64`, `u128`. Overflow wraps around in release builds and panics in debug builds.
- Go: `uint8` (`byte`), `uint16`, `uint32`, `uint64`, `uint`. Overflow wraps around.
- Kotlin: `UByte`, `UShort`, `UInt`, `ULong`, implemented as value classes. Overflow wraps around.
- Swift: `UInt8` to `UInt64`, and `UInt`. Overflow traps; `&+` wraps around.

## Open questions

## Decision

There was no type for a byte or for 32-bit and 64-bit unsigned values: the elements of Bytes are Ints checked at run time, and hashes, random number generators and unsigned identifiers kept their bits in Int or Int64, where comparison, division, to_string and parse read them as signed. UInt8, UInt and UInt64 are added to core as Prelude types, which revises the plan in `bytes` to start fixed-width integers in x: they need literals and arithmetic operators, and a package outside core cannot give either, since there is no operator overloading. Overflow wraps around as it does for Int and Int64, so an operator means the same for every integer type, and checked_add and checked_sub detect overflow where it matters; Int and Int64 get checked_sub too. Unary minus on an unsigned type is E3003, since `0 - x` says the same thing explicitly. Conversions are placed only between neighbouring types so that their number does not grow with the square of the types, and the `*_bits` conversions read bits as they are for code ported from signed integers. Int8, Int16 and UInt16 are left out until there is packed storage that would give them a use, and Int32 is not added as a second name for Int. The three types are boundary types of external functions and have Encode, Decode and Shaped, with new Shape variants, which breaks exhaustive matches on Shape in a minor release. Making the elements of Bytes UInt8 is a separate proposal.
