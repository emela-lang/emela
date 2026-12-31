//! The builtin function table.
//!
//! Holds core functions that cannot be written in Emela (string operations, numeric conversion,
//! showing) and the Prelude functions, as functions whose names and types the compiler knows.
//! Name resolution and type inference look them up via `Builtin::lookup` and
//! `BuiltinInfo::scheme`; each backend maps `Builtin` to its own implementation.
//!
//! Functions writable in Emela, such as `List.map`, do not belong here (core is written in
//! Emela). Each row has exactly one `@intrinsic` declaration in the bundled sources (`lib/*.emel`),
//! and `Builtin::lookup_intrinsic` finds the row from the declaration.
//!
//! No two rows do the same thing under different names: a conversion lives only in the module
//! that depends on the other (`Int.to_string`, not also `String.from_int`; `Int64.from_int`, not
//! also `Int.to_int64`), as `[lib.api-rules]` asks.
//!
//! Types are written as [`Sig`], not as `emela_types::Ty`, because the `TyConId`s of `Option`,
//! `Bytes` and `Array` are assigned by the type checker's tables; [`Sig::to_ty`] takes them as an
//! argument ([`SigCons`]).

use emela_types::{Scheme, Ty, TyConId, TyParam};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Builtin {
    // String (spec 16.2).
    /// `String.length`: the number of grapheme clusters.
    StringLength,
    /// `String.byte_size`: the number of bytes in UTF-8.
    StringByteSize,
    /// `String.append(a, b)`．
    StringAppend,
    StringContains,
    StringStartsWith,
    StringEndsWith,
    /// `String.split(s, sep)`. An empty separator splits into graphemes.
    StringSplit,
    /// `String.chars`: one string per grapheme cluster.
    StringChars,
    /// `List.join(parts, sep)`, formerly `String.join`. It makes a String.
    StringJoin,
    /// `String.trim`: removes leading and trailing Unicode White_Space.
    StringTrim,
    /// `String.code_points`.
    StringCodePoints,
    /// `String.from_code_point`. `None` if not a Unicode scalar value.
    StringFromCodePoint,
    /// `String.ascii_lower` (private): `to_ascii_lowercase` without the wrapper. Only ASCII A to
    /// Z become a to z.
    StringAsciiLower,
    /// `String.ascii_upper` (private): `to_ascii_uppercase` without the wrapper. Only ASCII a to
    /// z become A to Z.
    StringAsciiUpper,
    /// `Rootstock.Repr.show_nested`: the Show of a value inside another value (spec 10.6),
    /// for the Show impls in core. Monomorphization replaces it with [`Builtin::ShowString`] for a
    /// String and with a call of `Show.show` for any other type, so backends never see it.
    ShowNested,

    // Int.
    IntToString,
    /// The body of `Int.parse`. Reads only decimal digits with an optional leading sign; anything
    /// else, or out of range, is `None`.
    IntParse,
    /// `Int.checked_add`. `None` on overflow.
    IntCheckedAdd,
    /// `Int.checked_sub`. `None` on overflow.
    IntCheckedSub,
    IntBitAnd,
    IntBitOr,
    IntBitXor,
    IntBitNot,
    /// `Int.shift_left(n, by)`. Shift amounts as in `[api.int]`.
    IntShiftLeft,
    /// `Int.shift_right(n, by)`. Keeps the sign (arithmetic shift).
    IntShiftRight,
    /// `Int.shift_right_unsigned(n, by)`. Fills the high bits with 0 (logical shift).
    IntShiftRightUnsigned,

    // Int64.
    Int64FromInt,
    Int64ToString,
    /// `Int64.to_int`. Keeps the low 32 bits.
    Int64ToInt,
    Int64BitAnd,
    Int64BitOr,
    Int64BitXor,
    Int64BitNot,
    Int64ShiftLeft,
    Int64ShiftRight,
    Int64ShiftRightUnsigned,
    /// `Int64.checked_add`. `None` on overflow.
    Int64CheckedAdd,
    /// `Int64.checked_sub`. `None` on overflow.
    Int64CheckedSub,

    // UInt8 (`[api.uint8]`). Arithmetic wraps modulo 2^8; shifts as in `[api.int]`, and
    // `shift_right` fills the high bits with 0.
    /// `UInt8.to_int`: the same value.
    UInt8ToInt,
    /// `UInt8.from_int`. `None` outside 0 to 255.
    UInt8FromInt,
    /// `UInt8.from_int_bits`: the low 8 bits.
    UInt8FromIntBits,
    UInt8ToString,
    /// The body of `UInt8.parse`. Reads only decimal digits with an optional leading `+`;
    /// anything else, or out of range, is `None`.
    UInt8Parse,
    /// `UInt8.checked_add`. `None` if the result is outside 0 to 255.
    UInt8CheckedAdd,
    /// `UInt8.checked_sub`. `None` if the result is below 0.
    UInt8CheckedSub,
    UInt8BitAnd,
    UInt8BitOr,
    UInt8BitXor,
    UInt8BitNot,
    UInt8ShiftLeft,
    UInt8ShiftRight,

    // UInt (`[api.uint]`). Arithmetic wraps modulo 2^32.
    /// `UInt.to_int64`: the same value.
    UIntToInt64,
    /// `UInt.from_int64`. `None` outside 0 to 2^32 - 1.
    UIntFromInt64,
    /// `UInt.from_int_bits`: the 32 bits read as unsigned.
    UIntFromIntBits,
    /// `UInt.to_int_bits`: the 32 bits read in two's complement.
    UIntToIntBits,
    UIntToString,
    /// The body of `UInt.parse`, as for [`Builtin::UInt8Parse`].
    UIntParse,
    UIntCheckedAdd,
    UIntCheckedSub,
    UIntBitAnd,
    UIntBitOr,
    UIntBitXor,
    UIntBitNot,
    UIntShiftLeft,
    UIntShiftRight,

    // UInt64 (`[api.uint64]`). Arithmetic wraps modulo 2^64.
    /// `UInt64.from_uint`: the same value.
    UInt64FromUInt,
    /// `UInt64.to_uint`. `None` if 2^32 or more.
    UInt64ToUInt,
    /// `UInt64.from_int64`. `None` if negative.
    UInt64FromInt64,
    /// `UInt64.to_int64`. `None` if 2^63 or more.
    UInt64ToInt64,
    /// `UInt64.from_int64_bits`: the 64 bits read as unsigned.
    UInt64FromInt64Bits,
    /// `UInt64.to_int64_bits`: the 64 bits read in two's complement.
    UInt64ToInt64Bits,
    UInt64ToString,
    /// The body of `UInt64.parse`, as for [`Builtin::UInt8Parse`].
    UInt64Parse,
    UInt64CheckedAdd,
    UInt64CheckedSub,
    UInt64BitAnd,
    UInt64BitOr,
    UInt64BitXor,
    UInt64BitNot,
    UInt64ShiftLeft,
    UInt64ShiftRight,

    // Float. Converting to Int is a defect if the result is NaN or outside the range of Int. This
    // follows the trap of WASM's `i32.trunc_f64_s`, and keeps NaN from silently becoming 0.
    FloatToString,
    /// `Float.from_int`. Every Int is exactly representable as a Float.
    FloatFromInt,
    /// The body of `Float.parse`. Reads only the forms `to_string` writes; anything else is
    /// `None`.
    FloatParse,
    FloatFloor,
    FloatCeil,
    /// Ties round away from zero.
    FloatRound,
    FloatTruncate,
    /// `Float.sqrt`. Correctly rounded. Experimental (`float-math`).
    FloatSqrt,
    /// `Float.to_bits`: the binary64 bits. One pattern for every NaN. Experimental (`float-bits`).
    FloatToBits,
    /// `Float.from_bits`: the binary64 value of a bit pattern. Experimental (`float-bits`).
    FloatFromBits,
    /// `Float.to_f32_bits`: the bits of the value converted to binary32. One pattern for every NaN.
    /// Experimental (`float-bits`).
    FloatToF32Bits,
    /// `Float.from_f32_bits`: a binary32 bit pattern converted to binary64. Experimental (`float-bits`).
    FloatFromF32Bits,

    // Std.Bytes (`[api.std.bytes]`). The rest of the module is written in Emela over these.
    /// `Bytes.from_list`. `None` if an element is outside 0 to 255.
    BytesFromList,
    BytesToList,
    BytesSize,
    /// `Bytes.get(b, index)`. `None` if out of range or negative.
    BytesGet,
    /// `Bytes.slice(b, from, to)`. Both ends are clamped to 0 to the size; empty if `from` is not
    /// less than `to`.
    BytesSlice,
    BytesConcat,
    /// `Bytes.encode_utf8`: the UTF-8 bytes of the string.
    BytesEncodeUtf8,
    /// `Rootstock.Repr.decode_valid_utf8`: the string of bytes that `decode_utf8` has already
    /// checked to be valid UTF-8. Backends need not check again.
    BytesDecodeValidUtf8,
    /// `Rootstock.Repr.unit_at(s, i)`: the unit of `s` at `i`, or -1 out of range. A unit is what the
    /// target's strings are made of: a UTF-8 byte (native, WASM) or a UTF-16 code unit (JS). In both,
    /// a unit below 0x80 is that ASCII character and never a part of another one. A String and a
    /// Bytes are one object in the low IR, so lowering to it turns this into `BytesGetOr`, and only
    /// the JS backend sees it. Compile-time evaluation does not know the target, so it stops here.
    StringUnitAt,
    /// `Rootstock.Repr.slice_units(s, from, to)`: the units of `s` in the range. Both ends must be at
    /// the boundary of a character of `s`, and `from` not above `to`: backends need not check. In the
    /// low IR it is `BytesSlice`, for the reason given at `StringUnitAt`.
    StringSliceUnits,

    // Std.Array (`[api.std.array]`). Generic in the element type `A`; backends read the element's
    // representation from the types of the arguments and of the result. The rest of the module is
    // written in Emela over these.
    /// `Array.from_list(xs)`: the elements in the order of `xs`.
    ArrayFromList,
    ArrayToList,
    /// `Array.fill(value, count)` (private): `Array.repeat` without the wrapper. Empty if `count`
    /// is not positive.
    ArrayFill,
    ArraySize,
    /// `Array.get(a, index)`. `None` if out of range or negative.
    ArrayGet,
    /// `Array.set(a, index, value)`. A defect if `index` is out of range or negative. Unlike every
    /// other builtin, it consumes its array argument (`heap::rc` in `emela-lir`): when that was the
    /// last reference, the runtime updates the array in place instead of copying it.
    ArraySet,
    /// `Array.slice(a, from, to)`. Both ends are clamped to 0 to the size; empty if `from` is not
    /// less than `to`.
    ArraySlice,
    ArrayConcat,

    // Prelude (spec 15.1).
    /// `panic(message)`.
    Panic,
    /// `todo()`. Raises a `not yet implemented` defect.
    Todo,
    /// `dbg(value)`. Prints the debug display of the value to stderr on one line and returns the
    /// value (spec 10.6). Takes no trait; what reaches a backend is shown by its structure
    /// ([`crate::mono`] rewrites the rest).
    Dbg,
    /// `inspect(value)`: the debug display of a value with Show (spec 10.6), a String quoted.
    /// What reaches a backend is shown by its structure, which is its Show.
    Inspect,

    // Internal builtins used only by lowering. Not in `ALL`, so sources cannot call them.
    /// Makes a cell holding one value (the state of a State, `[effect.state]`).
    CellNew,
    CellGet,
    /// Replaces the cell's contents. The value is `()`.
    CellSet,
    /// A String shown inside another value: quoted and escaped (spec 10.6). What
    /// [`Builtin::ShowNested`] becomes for a String, and what derived Show uses for a String field.
    ShowString,
    /// Prints the String as it is on one line to stderr. What `dbg` becomes for a value shown
    /// through its Show impl (spec 10.6). The value is `()`.
    DebugPrint,
    /// `(message, location)`: the defect of a failed assert, with the location of the assert
    /// expression outside the message (`[test.assert]`). What monomorphization makes of an assert
    /// whose sides are shown through a written Show impl. The location is a string literal.
    AssertFail,
    /// `Array.get_or(a, index, d)`: the element at `index`, or `d`. What the Core IR pass that
    /// fuses `Option.or(Array.get(a, index), d)` makes (`opt::fusion::option`). Every argument is
    /// evaluated once, in `a`, `index`, `d` order, and `d` is evaluated even when `index` is in
    /// range. A reference result (the element or `d`) is owned once more, as for every builtin.
    ArrayGetOr,
    /// `Array.load_unchecked(a, index)`: the element at `index`. What the Core IR pass that fuses
    /// `match Array.get(a, index) { … }` makes (`opt::fusion::option`); the caller has checked that
    /// `index` is in range. A reference result is owned once more.
    ArrayLoadUnchecked,
    /// `$Array.store_unchecked(a, index, value)`: `a` with the element at `index` replaced, written
    /// into `a` itself. Only the low IR makes it (`emela_lir::opt::array_loops`), for elements that
    /// are numbers, where it has proved that `index` is in range and that nothing else holds `a`.
    /// It consumes `a` and returns the same array, so it neither copies nor raises a defect.
    ArrayStoreUnchecked,
    /// `$Array.map_range(lo, hi, f)`: the array of `f(i)` for each `i` in `lo..hi`, in ascending
    /// order. What the Core IR pass that fuses
    /// `Array.from_list(List.map(List.range(lo, hi), f))` makes (`opt::fusion::list`); it builds neither
    /// the range nor the mapped list. `f` is pure (no evidence table, no failure, no suspension)
    /// and is called `max(0, hi - lo)` times, unless it raises a defect: a defect is not part of
    /// its type, so it stops the call at the first one, and the array is released with the
    /// elements already written. The type arguments are the element type and the type of `f`.
    ArrayMapRange,
    /// `Bytes.get_or(b, index, d)`: the byte at `index`, or `d`. What the Core IR passes that fuse
    /// `Option.or` and a `match` on `Bytes.get(b, index)` make (`opt::fusion::option`). Every
    /// argument is evaluated once, in `b`, `index`, `d` order, and `d` is evaluated even when
    /// `index` is in range.
    BytesGetOr,
    /// `$Bytes.load_unchecked(b, index)`: the byte at `index`, in `0..=255`. Only the low IR makes
    /// it (`emela_lir::opt::array_loops`), where it has proved that `0 <= index < Bytes.size(b)`.
    BytesLoadUnchecked,
    /// The content of the field with this index of a record, where the field was a cell. Made only in
    /// the low IR (`emela_lir::opt::cell_fields`). Like [`Builtin::CellGet`], it reads what the field
    /// holds now, so it does not move across a [`Builtin::FieldSet`]. The arguments are the record.
    FieldGet(u16),
    /// Replaces the content of such a field. The arguments are the record and the content, and the
    /// value is `()`. Made only in the low IR.
    FieldSet(u16),
    /// `$Int.parse_i64(s)`: parses a decimal `Int` into an `Int64`, returning `i64::MIN` on
    /// invalid/out-of-range input without heap-allocating `Option[Int]`. Only the low IR makes it.
    IntParseI64,
}

/// A simple representation of builtin types, converted to the type checker's `Ty` by `Sig::to_ty`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sig {
    Int,
    Int64,
    UInt8,
    UInt,
    UInt64,
    Float,
    Bool,
    String,
    /// `Std.Bytes.Bytes`.
    Bytes,
    /// `Std.Array.Array[A]`.
    Array(&'static Sig),
    Unit,
    Never,
    List(&'static Sig),
    Option(&'static Sig),
    /// A type parameter of the function; becomes `Ty::Bound(i)`.
    Param(u32),
}

/// The `TyConId`s of the named types a [`Sig`] can refer to, assigned by the type checker's
/// tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SigCons {
    /// Prelude's `Option`.
    pub option: TyConId,
    /// `Std.Bytes.Bytes`.
    pub bytes: TyConId,
    /// `Std.Array.Array`.
    pub array: TyConId,
}

impl Sig {
    pub fn to_ty(self, cons: SigCons) -> Ty {
        match self {
            Sig::Int => Ty::INT,
            Sig::Int64 => Ty::INT64,
            Sig::UInt8 => Ty::UINT8,
            Sig::UInt => Ty::UINT,
            Sig::UInt64 => Ty::UINT64,
            Sig::Float => Ty::FLOAT,
            Sig::Bool => Ty::BOOL,
            Sig::String => Ty::STRING,
            Sig::Bytes => Ty::named(cons.bytes, []),
            Sig::Array(t) => Ty::named(cons.array, [t.to_ty(cons)]),
            Sig::Unit => Ty::UNIT,
            Sig::Never => Ty::Never,
            Sig::List(t) => Ty::list(t.to_ty(cons)),
            Sig::Option(t) => Ty::named(cons.option, [t.to_ty(cons)]),
            Sig::Param(i) => Ty::Bound(i),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinInfo {
    /// The module name used to qualify. `None` for Prelude functions (called unqualified).
    pub module: Option<&'static str>,
    pub name: &'static str,
    /// The number of type parameters, referred to by `Sig::Param(i)` in `params` and `ret`.
    pub ty_params: u32,
    pub params: &'static [Sig],
    pub ret: Sig,
    /// The Prelude only holds pure functions (spec 15.1), so every row but `dbg`, which
    /// writes to stderr and has Io in R (`[effect.host-access]`), is `true`.
    pub pure: bool,
}

impl BuiltinInfo {
    /// A qualified name like `String.length`; just the name for Prelude functions.
    pub fn path(&self) -> String {
        match self.module {
            Some(m) => format!("{m}.{}", self.name),
            None => self.name.to_owned(),
        }
    }

    /// The type scheme for type inference, with type parameters named `A`, `B`, ….
    pub fn scheme(&self, cons: SigCons) -> Scheme {
        let params = (0..self.ty_params)
            .map(|i| TyParam::new(char::from(b'A' + i as u8).to_string()))
            .collect();
        let ty = Ty::func(
            self.params.iter().map(|p| p.to_ty(cons)),
            self.ret.to_ty(cons),
        );
        Scheme::new(params, ty)
    }
}

const fn info(
    module: Option<&'static str>,
    name: &'static str,
    params: &'static [Sig],
    ret: Sig,
) -> BuiltinInfo {
    BuiltinInfo {
        module,
        name,
        ty_params: 0,
        params,
        ret,
        pure: true,
    }
}

const S: Option<&str> = Some("String");
const I: Option<&str> = Some("Int");
const L: Option<&str> = Some("Int64");
const U8: Option<&str> = Some("UInt8");
const U: Option<&str> = Some("UInt");
const U64: Option<&str> = Some("UInt64");
const F: Option<&str> = Some("Float");
const B: Option<&str> = Some("Std.Bytes");
const A: Option<&str> = Some("Std.Array");

/// A row of `Std.Array`, generic in the element type `A` (`Param(0)`).
const fn array(name: &'static str, params: &'static [Sig], ret: Sig) -> BuiltinInfo {
    BuiltinInfo {
        ty_params: 1,
        ..info(A, name, params, ret)
    }
}

impl Builtin {
    pub const ALL: &'static [Builtin] = &[
        Builtin::StringLength,
        Builtin::StringByteSize,
        Builtin::StringAppend,
        Builtin::StringContains,
        Builtin::StringStartsWith,
        Builtin::StringEndsWith,
        Builtin::StringSplit,
        Builtin::StringChars,
        Builtin::StringJoin,
        Builtin::StringTrim,
        Builtin::StringCodePoints,
        Builtin::StringFromCodePoint,
        Builtin::StringAsciiLower,
        Builtin::StringAsciiUpper,
        Builtin::ShowNested,
        Builtin::IntToString,
        Builtin::IntParse,
        Builtin::IntCheckedAdd,
        Builtin::IntCheckedSub,
        Builtin::IntBitAnd,
        Builtin::IntBitOr,
        Builtin::IntBitXor,
        Builtin::IntBitNot,
        Builtin::IntShiftLeft,
        Builtin::IntShiftRight,
        Builtin::IntShiftRightUnsigned,
        Builtin::Int64FromInt,
        Builtin::Int64ToString,
        Builtin::Int64ToInt,
        Builtin::Int64BitAnd,
        Builtin::Int64BitOr,
        Builtin::Int64BitXor,
        Builtin::Int64BitNot,
        Builtin::Int64ShiftLeft,
        Builtin::Int64ShiftRight,
        Builtin::Int64ShiftRightUnsigned,
        Builtin::Int64CheckedAdd,
        Builtin::Int64CheckedSub,
        Builtin::UInt8ToInt,
        Builtin::UInt8FromInt,
        Builtin::UInt8FromIntBits,
        Builtin::UInt8ToString,
        Builtin::UInt8Parse,
        Builtin::UInt8CheckedAdd,
        Builtin::UInt8CheckedSub,
        Builtin::UInt8BitAnd,
        Builtin::UInt8BitOr,
        Builtin::UInt8BitXor,
        Builtin::UInt8BitNot,
        Builtin::UInt8ShiftLeft,
        Builtin::UInt8ShiftRight,
        Builtin::UIntToInt64,
        Builtin::UIntFromInt64,
        Builtin::UIntFromIntBits,
        Builtin::UIntToIntBits,
        Builtin::UIntToString,
        Builtin::UIntParse,
        Builtin::UIntCheckedAdd,
        Builtin::UIntCheckedSub,
        Builtin::UIntBitAnd,
        Builtin::UIntBitOr,
        Builtin::UIntBitXor,
        Builtin::UIntBitNot,
        Builtin::UIntShiftLeft,
        Builtin::UIntShiftRight,
        Builtin::UInt64FromUInt,
        Builtin::UInt64ToUInt,
        Builtin::UInt64FromInt64,
        Builtin::UInt64ToInt64,
        Builtin::UInt64FromInt64Bits,
        Builtin::UInt64ToInt64Bits,
        Builtin::UInt64ToString,
        Builtin::UInt64Parse,
        Builtin::UInt64CheckedAdd,
        Builtin::UInt64CheckedSub,
        Builtin::UInt64BitAnd,
        Builtin::UInt64BitOr,
        Builtin::UInt64BitXor,
        Builtin::UInt64BitNot,
        Builtin::UInt64ShiftLeft,
        Builtin::UInt64ShiftRight,
        Builtin::FloatToString,
        Builtin::FloatFromInt,
        Builtin::FloatParse,
        Builtin::FloatFloor,
        Builtin::FloatCeil,
        Builtin::FloatRound,
        Builtin::FloatTruncate,
        Builtin::FloatSqrt,
        Builtin::FloatToBits,
        Builtin::FloatFromBits,
        Builtin::FloatToF32Bits,
        Builtin::FloatFromF32Bits,
        Builtin::BytesFromList,
        Builtin::BytesToList,
        Builtin::BytesSize,
        Builtin::BytesGet,
        Builtin::BytesSlice,
        Builtin::BytesConcat,
        Builtin::BytesEncodeUtf8,
        Builtin::BytesDecodeValidUtf8,
        Builtin::StringUnitAt,
        Builtin::StringSliceUnits,
        Builtin::ArrayFromList,
        Builtin::ArrayToList,
        Builtin::ArrayFill,
        Builtin::ArraySize,
        Builtin::ArrayGet,
        Builtin::ArraySet,
        Builtin::ArraySlice,
        Builtin::ArrayConcat,
        Builtin::Panic,
        Builtin::Todo,
        Builtin::Dbg,
        Builtin::Inspect,
    ];

    pub const fn info(self) -> BuiltinInfo {
        use Sig::*;
        const STRS: Sig = List(&String);
        const ARR: Sig = Array(&Param(0));
        match self {
            Builtin::StringLength => info(S, "length", &[String], Int),
            Builtin::StringByteSize => info(S, "byte_size", &[String], Int),
            Builtin::StringAppend => info(S, "append", &[String, String], String),
            Builtin::StringContains => info(S, "contains", &[String, String], Bool),
            Builtin::StringStartsWith => info(S, "starts_with", &[String, String], Bool),
            Builtin::StringEndsWith => info(S, "ends_with", &[String, String], Bool),
            Builtin::StringSplit => info(S, "split", &[String, String], STRS),
            Builtin::StringChars => info(S, "chars", &[String], STRS),
            Builtin::StringJoin => info(Some("List"), "join", &[STRS, String], String),
            Builtin::StringTrim => info(S, "trim", &[String], String),
            Builtin::StringCodePoints => info(S, "code_points", &[String], List(&Int)),
            Builtin::StringFromCodePoint => info(S, "from_code_point", &[Int], Option(&String)),
            Builtin::StringAsciiLower => info(S, "ascii_lower", &[String], String),
            Builtin::StringAsciiUpper => info(S, "ascii_upper", &[String], String),
            Builtin::ShowNested => BuiltinInfo {
                ty_params: 1,
                ..info(Some("Rootstock.Repr"), "show_nested", &[Param(0)], String)
            },
            Builtin::IntToString => info(I, "to_string", &[Int], String),
            Builtin::IntParse => info(I, "parse_or_none", &[String], Option(&Int)),
            Builtin::IntCheckedAdd => info(I, "checked_add", &[Int, Int], Option(&Int)),
            Builtin::IntCheckedSub => info(I, "checked_sub", &[Int, Int], Option(&Int)),
            Builtin::IntBitAnd => info(I, "bit_and", &[Int, Int], Int),
            Builtin::IntBitOr => info(I, "bit_or", &[Int, Int], Int),
            Builtin::IntBitXor => info(I, "bit_xor", &[Int, Int], Int),
            Builtin::IntBitNot => info(I, "bit_not", &[Int], Int),
            Builtin::IntShiftLeft => info(I, "shift_left", &[Int, Int], Int),
            Builtin::IntShiftRight => info(I, "shift_right", &[Int, Int], Int),
            Builtin::IntShiftRightUnsigned => info(I, "shift_right_unsigned", &[Int, Int], Int),
            Builtin::Int64FromInt => info(L, "from_int", &[Int], Int64),
            Builtin::Int64ToString => info(L, "to_string", &[Int64], String),
            Builtin::Int64ToInt => info(L, "to_int", &[Int64], Int),
            Builtin::Int64BitAnd => info(L, "bit_and", &[Int64, Int64], Int64),
            Builtin::Int64BitOr => info(L, "bit_or", &[Int64, Int64], Int64),
            Builtin::Int64BitXor => info(L, "bit_xor", &[Int64, Int64], Int64),
            Builtin::Int64BitNot => info(L, "bit_not", &[Int64], Int64),
            Builtin::Int64ShiftLeft => info(L, "shift_left", &[Int64, Int], Int64),
            Builtin::Int64ShiftRight => info(L, "shift_right", &[Int64, Int], Int64),
            Builtin::Int64ShiftRightUnsigned => {
                info(L, "shift_right_unsigned", &[Int64, Int], Int64)
            }
            Builtin::Int64CheckedAdd => info(L, "checked_add", &[Int64, Int64], Option(&Int64)),
            Builtin::Int64CheckedSub => info(L, "checked_sub", &[Int64, Int64], Option(&Int64)),
            Builtin::UInt8ToInt => info(U8, "to_int", &[UInt8], Int),
            Builtin::UInt8FromInt => info(U8, "from_int", &[Int], Option(&UInt8)),
            Builtin::UInt8FromIntBits => info(U8, "from_int_bits", &[Int], UInt8),
            Builtin::UInt8ToString => info(U8, "to_string", &[UInt8], String),
            Builtin::UInt8Parse => info(U8, "parse_or_none", &[String], Option(&UInt8)),
            Builtin::UInt8CheckedAdd => info(U8, "checked_add", &[UInt8, UInt8], Option(&UInt8)),
            Builtin::UInt8CheckedSub => info(U8, "checked_sub", &[UInt8, UInt8], Option(&UInt8)),
            Builtin::UInt8BitAnd => info(U8, "bit_and", &[UInt8, UInt8], UInt8),
            Builtin::UInt8BitOr => info(U8, "bit_or", &[UInt8, UInt8], UInt8),
            Builtin::UInt8BitXor => info(U8, "bit_xor", &[UInt8, UInt8], UInt8),
            Builtin::UInt8BitNot => info(U8, "bit_not", &[UInt8], UInt8),
            Builtin::UInt8ShiftLeft => info(U8, "shift_left", &[UInt8, Int], UInt8),
            Builtin::UInt8ShiftRight => info(U8, "shift_right", &[UInt8, Int], UInt8),
            Builtin::UIntToInt64 => info(U, "to_int64", &[UInt], Int64),
            Builtin::UIntFromInt64 => info(U, "from_int64", &[Int64], Option(&UInt)),
            Builtin::UIntFromIntBits => info(U, "from_int_bits", &[Int], UInt),
            Builtin::UIntToIntBits => info(U, "to_int_bits", &[UInt], Int),
            Builtin::UIntToString => info(U, "to_string", &[UInt], String),
            Builtin::UIntParse => info(U, "parse_or_none", &[String], Option(&UInt)),
            Builtin::UIntCheckedAdd => info(U, "checked_add", &[UInt, UInt], Option(&UInt)),
            Builtin::UIntCheckedSub => info(U, "checked_sub", &[UInt, UInt], Option(&UInt)),
            Builtin::UIntBitAnd => info(U, "bit_and", &[UInt, UInt], UInt),
            Builtin::UIntBitOr => info(U, "bit_or", &[UInt, UInt], UInt),
            Builtin::UIntBitXor => info(U, "bit_xor", &[UInt, UInt], UInt),
            Builtin::UIntBitNot => info(U, "bit_not", &[UInt], UInt),
            Builtin::UIntShiftLeft => info(U, "shift_left", &[UInt, Int], UInt),
            Builtin::UIntShiftRight => info(U, "shift_right", &[UInt, Int], UInt),
            Builtin::UInt64FromUInt => info(U64, "from_uint", &[UInt], UInt64),
            Builtin::UInt64ToUInt => info(U64, "to_uint", &[UInt64], Option(&UInt)),
            Builtin::UInt64FromInt64 => info(U64, "from_int64", &[Int64], Option(&UInt64)),
            Builtin::UInt64ToInt64 => info(U64, "to_int64", &[UInt64], Option(&Int64)),
            Builtin::UInt64FromInt64Bits => info(U64, "from_int64_bits", &[Int64], UInt64),
            Builtin::UInt64ToInt64Bits => info(U64, "to_int64_bits", &[UInt64], Int64),
            Builtin::UInt64ToString => info(U64, "to_string", &[UInt64], String),
            Builtin::UInt64Parse => info(U64, "parse_or_none", &[String], Option(&UInt64)),
            Builtin::UInt64CheckedAdd => {
                info(U64, "checked_add", &[UInt64, UInt64], Option(&UInt64))
            }
            Builtin::UInt64CheckedSub => {
                info(U64, "checked_sub", &[UInt64, UInt64], Option(&UInt64))
            }
            Builtin::UInt64BitAnd => info(U64, "bit_and", &[UInt64, UInt64], UInt64),
            Builtin::UInt64BitOr => info(U64, "bit_or", &[UInt64, UInt64], UInt64),
            Builtin::UInt64BitXor => info(U64, "bit_xor", &[UInt64, UInt64], UInt64),
            Builtin::UInt64BitNot => info(U64, "bit_not", &[UInt64], UInt64),
            Builtin::UInt64ShiftLeft => info(U64, "shift_left", &[UInt64, Int], UInt64),
            Builtin::UInt64ShiftRight => info(U64, "shift_right", &[UInt64, Int], UInt64),
            Builtin::FloatToString => info(F, "to_string", &[Float], String),
            Builtin::FloatFromInt => info(F, "from_int", &[Int], Float),
            Builtin::FloatParse => info(F, "parse_or_none", &[String], Option(&Float)),
            Builtin::FloatFloor => info(F, "floor", &[Float], Int),
            Builtin::FloatCeil => info(F, "ceil", &[Float], Int),
            Builtin::FloatRound => info(F, "round", &[Float], Int),
            Builtin::FloatTruncate => info(F, "truncate", &[Float], Int),
            Builtin::FloatSqrt => info(F, "sqrt", &[Float], Float),
            Builtin::FloatToBits => info(F, "to_bits", &[Float], UInt64),
            Builtin::FloatFromBits => info(F, "from_bits", &[UInt64], Float),
            Builtin::FloatToF32Bits => info(F, "to_f32_bits", &[Float], UInt),
            Builtin::FloatFromF32Bits => info(F, "from_f32_bits", &[UInt], Float),
            Builtin::BytesFromList => info(B, "from_list", &[List(&Int)], Option(&Bytes)),
            Builtin::BytesToList => info(B, "to_list", &[Bytes], List(&Int)),
            Builtin::BytesSize => info(B, "size", &[Bytes], Int),
            Builtin::BytesGet => info(B, "get", &[Bytes, Int], Option(&Int)),
            Builtin::BytesSlice => info(B, "slice", &[Bytes, Int, Int], Bytes),
            Builtin::BytesConcat => info(B, "concat", &[List(&Bytes)], Bytes),
            Builtin::BytesEncodeUtf8 => info(B, "encode_utf8", &[String], Bytes),
            Builtin::BytesDecodeValidUtf8 => BuiltinInfo {
                ty_params: 1,
                ..info(
                    Some("Rootstock.Repr"),
                    "decode_valid_utf8",
                    &[Param(0)],
                    String,
                )
            },
            Builtin::StringUnitAt => info(Some("Rootstock.Repr"), "unit_at", &[String, Int], Int),
            Builtin::StringSliceUnits => info(
                Some("Rootstock.Repr"),
                "slice_units",
                &[String, Int, Int],
                String,
            ),
            Builtin::ArrayFromList => array("from_list", &[List(&Param(0))], ARR),
            Builtin::ArrayToList => array("to_list", &[ARR], List(&Param(0))),
            Builtin::ArrayFill => array("fill", &[Param(0), Int], ARR),
            Builtin::ArraySize => array("size", &[ARR], Int),
            Builtin::ArrayGet => array("get", &[ARR, Int], Option(&Param(0))),
            Builtin::ArraySet => array("set", &[ARR, Int, Param(0)], ARR),
            Builtin::ArraySlice => array("slice", &[ARR, Int, Int], ARR),
            Builtin::ArrayConcat => array("concat", &[List(&ARR)], ARR),
            Builtin::Panic => info(None, "panic", &[String], Never),
            Builtin::Todo => info(None, "todo", &[], Never),
            Builtin::Dbg => BuiltinInfo {
                pure: false,
                ty_params: 1,
                ..info(None, "dbg", &[Param(0)], Param(0))
            },
            Builtin::Inspect => BuiltinInfo {
                ty_params: 1,
                ..info(None, "inspect", &[Param(0)], String)
            },
            // A cell's type cannot be written as a `Sig`, so the content type `A` stands in for
            // `Cell[A]` (it is never passed to type inference). The type argument is the content
            // type: `new(A) -> Cell[A]`, `get(Cell[A]) -> A`, `set(Cell[A], A) -> ()`.
            Builtin::CellNew => BuiltinInfo {
                pure: false,
                ty_params: 1,
                ..info(Some("$Cell"), "new", &[Param(0)], Param(0))
            },
            Builtin::CellGet => BuiltinInfo {
                pure: false,
                ty_params: 1,
                ..info(Some("$Cell"), "get", &[Param(0)], Param(0))
            },
            Builtin::CellSet => BuiltinInfo {
                pure: false,
                ty_params: 1,
                ..info(Some("$Cell"), "set", &[Param(0), Param(0)], Unit)
            },
            Builtin::ShowString => info(Some("$Show"), "string", &[String], String),
            Builtin::DebugPrint => BuiltinInfo {
                pure: false,
                ..info(Some("$Debug"), "print", &[String], Unit)
            },
            Builtin::AssertFail => info(Some("$Assert"), "fail", &[String, String], Never),
            // Internal builtins of the Array module used only by the Core IR passes. They are not
            // in `ALL`, so sources cannot call them.
            Builtin::ArrayGetOr => BuiltinInfo {
                ty_params: 1,
                ..info(Some("$Array"), "get_or", &[ARR, Int, Param(0)], Param(0))
            },
            Builtin::ArrayLoadUnchecked => BuiltinInfo {
                ty_params: 1,
                ..info(Some("$Array"), "load_unchecked", &[ARR, Int], Param(0))
            },
            Builtin::ArrayStoreUnchecked => BuiltinInfo {
                ty_params: 1,
                ..info(
                    Some("$Array"),
                    "store_unchecked",
                    &[ARR, Int, Param(0)],
                    ARR,
                )
            },
            // The type arguments are the element type `A` and the type of `f`: `Sig` cannot write a
            // function parameter, so it is a type parameter of this row.
            Builtin::ArrayMapRange => BuiltinInfo {
                ty_params: 2,
                ..info(
                    Some("$Array"),
                    "map_range",
                    &[Int, Int, Param(1)],
                    Array(&Param(0)),
                )
            },
            Builtin::BytesGetOr => info(Some("$Bytes"), "get_or", &[Bytes, Int, Int], Int),
            Builtin::BytesLoadUnchecked => {
                info(Some("$Bytes"), "load_unchecked", &[Bytes, Int], Int)
            }
            Builtin::FieldGet(_) => BuiltinInfo {
                pure: false,
                ty_params: 2,
                ..info(Some("$Field"), "get", &[Param(0)], Param(1))
            },
            Builtin::FieldSet(_) => BuiltinInfo {
                pure: false,
                ty_params: 2,
                ..info(Some("$Field"), "set", &[Param(0), Param(1)], Unit)
            },
            Builtin::IntParseI64 => info(Some("$Int"), "parse_i64", &[String], Int64),
        }
    }

    pub fn arity(self) -> usize {
        self.info().params.len()
    }

    /// Prelude functions use `None` for `module`.
    pub fn lookup(module: Option<&str>, name: &str) -> Option<Builtin> {
        Builtin::ALL.iter().copied().find(|b| {
            let i = b.info();
            i.module == module && i.name == name
        })
    }

    /// Looks up from an `@intrinsic` declaration in the bundled sources. `module` is a module name
    /// from `crate::core_sources`; declarations in the Prelude source (`crate::PRELUDE`) match rows
    /// whose `module` is `None`.
    pub fn lookup_intrinsic(module: &str, name: &str) -> Option<Builtin> {
        let module = (module != crate::PRELUDE).then_some(module);
        Builtin::lookup(module, name)
    }
}
