//! Which runtime function implements each builtin.
//!
//! The builtin table (`emela_core::intrinsics`) only knows names and types; the implementations
//! live in `runtime.mjs`. The match is exhaustive, so adding a builtin fails to compile until the
//! JS backend implements it.
//!
//! Identity conversions such as `Int.to_float` are also runtime calls, so every builtin is
//! emitted the same way.

use emela_core::Builtin;

/// The name of the function in `runtime.mjs` that implements `op`.
pub(crate) fn runtime_name(op: Builtin) -> &'static str {
    match op {
        Builtin::StringLength => "$strlen",
        Builtin::StringByteSize => "$strbytes",
        Builtin::StringAppend => "$strcat",
        Builtin::StringContains => "$strhas",
        Builtin::StringStartsWith => "$strstarts",
        Builtin::StringEndsWith => "$strends",
        Builtin::StringSplit => "$strsplit",
        Builtin::StringChars => "$strchars",
        Builtin::StringJoin => "$strjoin",
        Builtin::StringTrim => "$strtrim",
        Builtin::StringCodePoints => "$strcodepoints",
        Builtin::StringFromCodePoint => "$strfromcodepoint",
        Builtin::StringAsciiLower => "$strAsciiLower",
        Builtin::StringAsciiUpper => "$strAsciiUpper",
        Builtin::IntToString => "$showInt",
        Builtin::IntParse => "$iparse",
        Builtin::IntCheckedAdd => "$icheckedAdd",
        Builtin::IntCheckedSub => "$icheckedSub",
        Builtin::IntBitAnd => "$iand",
        Builtin::IntBitOr => "$ior",
        Builtin::IntBitXor => "$ixor",
        Builtin::IntBitNot => "$inot",
        Builtin::IntShiftLeft => "$ishl",
        Builtin::IntShiftRight => "$ishr",
        Builtin::IntShiftRightUnsigned => "$iushr",
        Builtin::Int64FromInt => "$itol",
        Builtin::Int64ToString => "$showInt64",
        Builtin::Int64ToInt => "$ltoi",
        Builtin::Int64BitAnd => "$land",
        Builtin::Int64BitOr => "$lor",
        Builtin::Int64BitXor => "$lxor",
        Builtin::Int64BitNot => "$lnot",
        Builtin::Int64ShiftLeft => "$lshl",
        Builtin::Int64ShiftRight => "$lshr",
        Builtin::Int64ShiftRightUnsigned => "$lushr",
        Builtin::Int64CheckedAdd => "$lcheckedAdd",
        Builtin::Int64CheckedSub => "$lcheckedSub",
        // The same number, as for `Float.from_int`.
        Builtin::UInt8ToInt => "$itof",
        Builtin::UInt8FromInt => "$u8FromInt",
        Builtin::UInt8FromIntBits => "$u8FromIntBits",
        Builtin::UInt8ToString => "$showInt",
        Builtin::UInt8Parse => "$u8parse",
        Builtin::UInt8CheckedAdd => "$u8checkedAdd",
        Builtin::UInt8CheckedSub => "$ucheckedSub",
        Builtin::UInt8BitAnd => "$iand",
        Builtin::UInt8BitOr => "$ior",
        Builtin::UInt8BitXor => "$ixor",
        Builtin::UInt8BitNot => "$u8not",
        Builtin::UInt8ShiftLeft => "$u8shl",
        Builtin::UInt8ShiftRight => "$u8shr",
        // The same value as a BigInt, as for `Int64.from_int`.
        Builtin::UIntToInt64 => "$itol",
        Builtin::UIntFromInt64 => "$uFromInt64",
        Builtin::UIntFromIntBits => "$uFromIntBits",
        Builtin::UIntToIntBits => "$uToIntBits",
        Builtin::UIntToString => "$showInt",
        Builtin::UIntParse => "$uparse",
        Builtin::UIntCheckedAdd => "$ucheckedAdd",
        Builtin::UIntCheckedSub => "$ucheckedSub",
        Builtin::UIntBitAnd => "$uand",
        Builtin::UIntBitOr => "$uor",
        Builtin::UIntBitXor => "$uxor",
        Builtin::UIntBitNot => "$unot",
        Builtin::UIntShiftLeft => "$ushl",
        Builtin::UIntShiftRight => "$ushr",
        Builtin::UInt64FromUInt => "$itol",
        Builtin::UInt64ToUInt => "$ulToUInt",
        Builtin::UInt64FromInt64 => "$ulFromInt64",
        Builtin::UInt64ToInt64 => "$ulToInt64",
        Builtin::UInt64FromInt64Bits => "$ulFromInt64Bits",
        Builtin::UInt64ToInt64Bits => "$ulToInt64Bits",
        Builtin::UInt64ToString => "$showInt64",
        Builtin::UInt64Parse => "$ulparse",
        Builtin::UInt64CheckedAdd => "$ulcheckedAdd",
        Builtin::UInt64CheckedSub => "$ulcheckedSub",
        Builtin::UInt64BitAnd => "$land",
        Builtin::UInt64BitOr => "$lor",
        Builtin::UInt64BitXor => "$lxor",
        Builtin::UInt64BitNot => "$ulnot",
        Builtin::UInt64ShiftLeft => "$ulshl",
        Builtin::UInt64ShiftRight => "$ulshr",
        Builtin::FloatToString => "$showFloat",
        Builtin::FloatFromInt => "$itof",
        Builtin::FloatParse => "$fparse",
        Builtin::FloatFloor => "$ffloor",
        Builtin::FloatCeil => "$fceil",
        Builtin::FloatRound => "$fround",
        Builtin::FloatTruncate => "$ftrunc",
        Builtin::FloatSqrt => "$fsqrt",
        Builtin::FloatToBits => "$fToBits",
        Builtin::FloatFromBits => "$fFromBits",
        Builtin::FloatToF32Bits => "$fToF32Bits",
        Builtin::FloatFromF32Bits => "$fFromF32Bits",
        Builtin::BytesFromList => "$bytesFromList",
        Builtin::BytesToList => "$bytesToList",
        Builtin::BytesSize => "$bytesSize",
        Builtin::BytesGet => "$bytesGet",
        Builtin::BytesGetOr => "$bytesGetOr",
        Builtin::BytesSlice => "$bytesSlice",
        Builtin::BytesConcat => "$bytesConcat",
        Builtin::BytesEncodeUtf8 => "$bytesEncodeUtf8",
        Builtin::BytesDecodeValidUtf8 => "$bytesDecodeValidUtf8",
        Builtin::StringUnitAt => "$stringUnitAt",
        Builtin::StringSliceUnits => "$stringSliceUnits",
        Builtin::ArrayFromList => "$arrayFromList",
        Builtin::ArrayFill => "$arrayFill",
        Builtin::ArrayToList => "$arrayToList",
        Builtin::ArraySize => "$arraySize",
        Builtin::ArrayGet => "$arrayGet",
        Builtin::ArrayGetOr => "$arrayGetOr",
        Builtin::ArrayLoadUnchecked => "$arrayLoadUnchecked",
        Builtin::ArraySet => "$arraySet",
        Builtin::ArraySlice => "$arraySlice",
        Builtin::ArrayConcat => "$arrayConcat",
        Builtin::ArrayMapRange => "$arrayMapRange",
        Builtin::Panic => "$panic",
        Builtin::Todo => "$todo",
        Builtin::Dbg => "$dbg",
        Builtin::Inspect => "$inspect",
        Builtin::CellNew => "$cellNew",
        Builtin::CellGet => "$cellGet",
        Builtin::CellSet => "$cellSet",
        Builtin::ShowString => "$showString",
        Builtin::DebugPrint => "$debugPrint",
        Builtin::AssertFail => "$assertDefect",
        Builtin::ShowNested => unreachable!("monomorphization replaces Rootstock.Repr.show_nested"),
        Builtin::ArrayStoreUnchecked => unreachable!("only the low IR has an unchecked store"),
        Builtin::BytesLoadUnchecked => unreachable!("only the low IR has an unchecked byte load"),
        Builtin::FieldGet(_) | Builtin::FieldSet(_) => {
            unreachable!("only the low IR has fields that are written")
        }
        Builtin::IntParseI64 => unreachable!("only the low IR has unboxed int parse"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RUNTIME;

    #[test]
    fn runtime_implements_every_builtin() {
        let internal = [
            Builtin::CellNew,
            Builtin::CellGet,
            Builtin::CellSet,
            Builtin::ShowString,
            Builtin::DebugPrint,
            Builtin::AssertFail,
            Builtin::ArrayGetOr,
            Builtin::ArrayLoadUnchecked,
            Builtin::ArrayMapRange,
            Builtin::BytesGetOr,
        ];
        let replaced = [Builtin::ShowNested];
        for &op in Builtin::ALL
            .iter()
            .chain(&internal)
            .filter(|op| !replaced.contains(op))
        {
            let name = runtime_name(op);
            let decl = format!("export function {name}(");
            assert!(
                RUNTIME.contains(&decl),
                "the runtime has no implementation {name} for {op:?}"
            );
        }
    }
}
