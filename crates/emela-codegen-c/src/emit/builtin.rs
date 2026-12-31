//! Builtin operations, emitted inline or as calls into the runtime.

use super::*;

impl Emitter<'_> {
    pub(super) fn builtin(
        &mut self,
        cx: &mut Cx<'_>,
        dst: Option<VarId>,
        op: Builtin,
        args: &[Operand],
    ) {
        let f = cx.f;
        let a: Vec<String> = args.iter().map(|o| self.operand(o)).collect();
        let named = |name: &str| call(name, &a);
        let e = match op {
            Builtin::StringLength => named("em_string_length"),
            Builtin::StringByteSize => named("em_string_byte_size"),
            Builtin::StringAppend => named("em_string_append"),
            Builtin::StringContains => named("em_string_contains"),
            Builtin::StringStartsWith => named("em_string_starts_with"),
            Builtin::StringEndsWith => named("em_string_ends_with"),
            Builtin::StringSplit => named("em_string_split"),
            Builtin::StringChars => named("em_string_chars"),
            Builtin::StringJoin => named("em_string_join"),
            Builtin::StringTrim => named("em_string_trim"),
            Builtin::StringCodePoints => named("em_string_code_points"),
            Builtin::StringFromCodePoint => named("em_string_from_code_point"),
            Builtin::StringAsciiLower => named("em_string_ascii_lower"),
            Builtin::StringAsciiUpper => named("em_string_ascii_upper"),
            // A Bytes has the representation of a String (a byte length and the bytes), so the
            // size and the steps between text and bytes are those of a String.
            Builtin::BytesSize => named("em_string_byte_size"),
            Builtin::BytesFromList => named("em_bytes_from_list"),
            Builtin::BytesToList => named("em_bytes_to_list"),
            Builtin::BytesGet => named("em_bytes_get"),
            Builtin::BytesGetOr => named("em_bytes_get_or"),
            Builtin::BytesLoadUnchecked => named("em_bytes_load_unchecked"),
            Builtin::BytesSlice => named("em_bytes_slice"),
            Builtin::BytesConcat => named("em_bytes_concat"),
            Builtin::BytesEncodeUtf8 | Builtin::BytesDecodeValidUtf8 => named("em_bytes_same"),
            // Arrays (`[api.std.array]`): the runtime reads from an array's descriptor whether its
            // elements are references, and an array of a value holds the structs inline, so the
            // descriptor also says the size of one.
            Builtin::ArrayFromList | Builtin::ArrayConcat => {
                let desc = self.array_of(dst.map(|d| f.vars[d].ty));
                let name = if op == Builtin::ArrayFromList {
                    "em_array_from_list"
                } else {
                    "em_array_concat"
                };
                call(name, [a[0].as_str(), desc.as_str()])
            }
            // The value is passed as a word, or as the address of a copy of the struct, so the value
            // itself can stay in registers.
            Builtin::ArrayFill => {
                let desc = self.array_of(dst.map(|d| f.vars[d].ty));
                let storage = dst
                    .map(|d| self.array_elem_storage(f.vars[d].ty))
                    .unwrap_or(ElemStorage::Word { refs: false });
                match args {
                    [value, _] => match storage {
                        ElemStorage::Inline { index, .. } => {
                            let copy = format!("({}[1]){{{}}}", self.values.get(index).c_ty, a[0]);
                            call("em_array_fill_agg", [copy, a[1].clone(), desc])
                        }
                        ElemStorage::Word { .. } => {
                            let value = self.word(f, value);
                            call("em_array_fill", [value, a[1].clone(), desc])
                        }
                    },
                    // A `()` has no representation and is not among the arguments.
                    _ => {
                        let value = word_of(Repr::Void, "0");
                        call("em_array_fill", [value, a[0].clone(), desc])
                    }
                }
            }
            Builtin::ArrayToList => match self.elem_storage_of(f, &args[0]) {
                ElemStorage::Inline { layout, .. } => {
                    let elem = self.elem_desc(&layout);
                    call("em_array_to_list_agg", [a[0].clone(), elem])
                }
                ElemStorage::Word { .. } => named("em_array_to_list"),
            },
            Builtin::ArraySize => named("em_array_size"),
            Builtin::ArrayGet => match self.elem_storage_of(f, &args[0]) {
                ElemStorage::Inline { layout, .. } => {
                    let elem = self.elem_desc(&layout);
                    call("em_array_get_agg", [a[0].clone(), a[1].clone(), elem])
                }
                ElemStorage::Word { .. } => named("em_array_get"),
            },
            // The Core IR fusions of `Option.or(Array.get(..), d)` and `match Array.get(..)`.
            // They return a word, unpacked into the destination's representation; a value is
            // written to the destination directly.
            Builtin::ArrayGetOr => match self.elem_storage_of(f, &args[0]) {
                ElemStorage::Inline { index, .. } => {
                    let Some(dst) = dst else {
                        self.internal(format!("get_or without a destination in {}", f.name));
                        return;
                    };
                    let d = self.operand(&args[2]);
                    let c_ty = self.values.get(index).c_ty.clone();
                    let (arr, idx) = (&a[0], &a[1]);
                    cx.w.assign(
                        &var(dst),
                        &format!(
                            "({idx} < 0 || {idx} >= EM_ARRAY_LEN({arr})) ? {d} : \
                             *({c_ty} *)em_array_at_agg({arr}, {idx}, sizeof({c_ty}))"
                        ),
                    );
                    return;
                }
                ElemStorage::Word { .. } => {
                    // A word array: `ref` is the static answer the inline read would otherwise
                    // read from the descriptor (see `elem_refs`).
                    let refs = self.elem_refs(f, args, &a[0]);
                    let d = self.word(f, &args[2]);
                    let value = call("em_array_get_or", [a[0].clone(), a[1].clone(), refs, d]);
                    match dst {
                        Some(d) => format!("{value}.{}", acc(f.vars[d].repr)),
                        None => value,
                    }
                }
            },
            Builtin::ArrayLoadUnchecked => match self.elem_storage_of(f, &args[0]) {
                ElemStorage::Inline { index, .. } => {
                    let Some(dst) = dst else {
                        self.internal(format!("a load without a destination in {}", f.name));
                        return;
                    };
                    let c_ty = self.values.get(index).c_ty.clone();
                    cx.w.assign(
                        &var(dst),
                        &format!(
                            "*({c_ty} *)em_array_at_agg({}, {}, sizeof({c_ty}))",
                            a[0], a[1]
                        ),
                    );
                    if let Operand::Var(arr_v) = args[0] {
                        cx.seq_agg_loads.insert(dst, (arr_v, args[1].clone()));
                    }
                    return;
                }
                ElemStorage::Word { .. } => match dst.map(|d| f.vars[d].repr) {
                    // A number is read through a pointer to numbers rather than as a word (see
                    // `EM_ARRAY_F64`).
                    Some(Repr::F64) => {
                        format!("EM_ARRAY_F64({0})[EM_READ_AT({0}, {1})]", a[0], a[1])
                    }
                    Some(Repr::I64) => {
                        format!("EM_ARRAY_I64({0})[EM_READ_AT({0}, {1})]", a[0], a[1])
                    }
                    // Read 32-bit scalar elements directly as `int32_t` rather than returning a
                    // 64-bit `em_word` through `em_array_load_unchecked`, so reads pair cleanly
                    // with both 32-bit and 64-bit stores without store-to-load forwarding stalls.
                    Some(Repr::I32) => {
                        let at = call("EM_READ_AT", [&a[0], &a[1]]);
                        call("EM_SLOT", [&a[0], &format!("1 + {at}"), "i"])
                    }
                    repr => {
                        let refs = self.elem_refs(f, args, &a[0]);
                        let value = call(
                            "em_array_load_unchecked",
                            [a[0].clone(), a[1].clone(), refs],
                        );
                        match repr {
                            Some(repr) => format!("{value}.{}", acc(repr)),
                            None => value,
                        }
                    }
                },
            },
            // The position is in range and nothing else holds the array (`opt::array_loops`), so
            // this is the store alone. Handles 1-word numbers, inline value-aggregates (`Body`),
            // and boxed ref-free aggregates (when kept boxed by `layout.rs`).
            Builtin::ArrayStoreUnchecked => match self.elem_storage_of(f, &args[0]) {
                ElemStorage::Inline { index: i, .. } => {
                    let c_ty = self.values.get(i).c_ty.clone();
                    let at = call("EM_WRITE_AT", [&a[0], &a[1]]);
                    if let Some(changed) = self.partial_agg_store_fields(f, cx, i, args) {
                        if changed.is_empty() {
                            cx.w.stmt(&format!("(void){at}"));
                        } else {
                            let ptr_init = format!(
                                "({c_ty} *)em_array_at_agg({}, {at}, sizeof({c_ty}))",
                                a[0]
                            );
                            cx.w.block(|w| {
                                w.decl(&format!("{c_ty} *"), "em_p", Some(&ptr_init));
                                for (member, rhs) in &changed {
                                    w.assign(&format!("em_p->{member}"), rhs);
                                }
                            });
                        }
                        return Self::assign(cx, dst, &a[0]);
                    }
                    cx.w.assign(
                        &format!("*({c_ty} *)em_array_at_agg({}, {at}, sizeof({c_ty}))", a[0]),
                        &a[2],
                    );
                    a[0].clone()
                }
                ElemStorage::Word { .. } => {
                    let repr = Self::operand_repr(f, &args[2]);
                    let at = call("EM_WRITE_AT", [&a[0], &a[1]]);
                    match repr {
                        Repr::F64 => {
                            cx.w.assign(&format!("EM_ARRAY_F64({})[{at}]", a[0]), &a[2]);
                        }
                        Repr::I64 => {
                            cx.w.assign(&format!("EM_ARRAY_I64({})[{at}]", a[0]), &a[2]);
                        }
                        Repr::I32 => {
                            // Store the whole 64-bit word (zeroing the upper 32 bits) so later
                            // whole-word readers (`em_array_set`, structural equality, etc.) never
                            // hit a 32-to-64-bit store-to-load forwarding stall or read padding.
                            set_slot(
                                &mut cx.w,
                                &a[0],
                                &format!("1 + {at}"),
                                &word_of(Repr::I32, &a[2]),
                            );
                        }
                        Repr::Ref => {
                            // Borrowed reference per `heap::rc`: dup incoming, drop overwritten.
                            cx.w.stmt(&call("em_dup", [&a[2]]));
                            cx.w.stmt(&format!(
                                "{{ em_ref em_old = {}->slots[1 + {at}].p; {}->slots[1 + {at}].p = {}; em_drop(em_old); }}",
                                a[0], a[0], a[2]
                            ));
                        }
                        Repr::Void => {
                            self.internal(format!(
                                "an unchecked store of a `{repr}` in {}",
                                f.name
                            ));
                            return;
                        }
                    }
                    a[0].clone()
                }
            },
            // Consumes the array (`heap::rc`); the value is passed as a word, or as the struct.
            Builtin::ArraySet => match self.elem_storage_of(f, &args[0]) {
                // The write in place is inline and typed. The runtime gets the address of a copy,
                // so the value itself can stay in registers.
                ElemStorage::Inline { index, .. } if dst.is_some() => {
                    let c_ty = self.values.get(index).c_ty.clone();
                    let value = self.operand(&args[2]);
                    let to = dst.map(var).unwrap_or_default();
                    cx.w.if_begin(&call("em_array_owned_at", [&a[0], &a[1]]));
                    if let Some(changed) = self.partial_agg_store_fields(f, cx, index, args) {
                        if !changed.is_empty() {
                            let ptr_init = format!(
                                "({c_ty} *)em_array_at_agg({}, {}, sizeof({c_ty}))",
                                a[0], a[1]
                            );
                            cx.w.block(|w| {
                                w.decl(&format!("{c_ty} *"), "em_p", Some(&ptr_init));
                                for (member, rhs) in &changed {
                                    w.assign(&format!("em_p->{member}"), rhs);
                                }
                            });
                        }
                    } else {
                        cx.w.assign(
                            &format!(
                                "*({c_ty} *)em_array_at_agg({}, {}, sizeof({c_ty}))",
                                a[0], a[1]
                            ),
                            &value,
                        );
                    }
                    cx.w.assign(&to, &a[0]);
                    cx.w.else_begin();
                    cx.w.decl(&c_ty, "copy", Some(&value));
                    cx.w.assign(
                        &to,
                        &call("em_array_set_agg", [a[0].as_str(), a[1].as_str(), "&copy"]),
                    );
                    cx.w.end();
                    return;
                }
                ElemStorage::Inline { .. } => {
                    let value = self.operand(&args[2]);
                    call(
                        "em_array_set_agg",
                        [a[0].clone(), a[1].clone(), format!("&{value}")],
                    )
                }
                ElemStorage::Word { .. } => {
                    let refs = self.elem_refs(f, args, &a[0]);
                    // A `()` has no representation and is not among the arguments.
                    let value = match args.get(2) {
                        Some(value) => self.word(f, value),
                        None => word_of(Repr::Void, "0"),
                    };
                    let slow = call("em_array_set", [a[0].clone(), a[1].clone(), value.clone()]);
                    match dst {
                        // Scalar elements own nothing, so the write in place is one store.
                        Some(d) if refs == "false" => {
                            cx.w.if_begin(&call("em_array_owned_at", [&a[0], &a[1]]));
                            set_slot(&mut cx.w, &a[0], &format!("1 + {}", a[1]), &value);
                            cx.w.assign(&var(d), &a[0]);
                            cx.w.else_begin();
                            cx.w.assign(&var(d), &slow);
                            cx.w.end();
                            return;
                        }
                        _ => slow,
                    }
                }
            },
            // The Core IR fusion of `Array.from_list(List.map(List.range(lo, hi), f))`: one array,
            // filled by calling `f` for each position. `f` is pure and takes one `Int`, so the
            // closure call is the environment and that value, returning the element's
            // representation. `em_array_new` leaves the elements uninitialized, so a defect from
            // `f` stops the loop at the first one, shortens the array to the elements already
            // written and releases it: nothing else releases the destination of a statement that
            // defects, because a destination is not live before its own statement. Nothing else
            // leaves the loop early (`f` neither fails nor suspends, and the builtin has no
            // interruption point).
            Builtin::ArrayMapRange => {
                let Some(d) = dst else {
                    self.internal(format!(
                        "`ArrayMapRange` without a destination in {}",
                        f.name
                    ));
                    return;
                };
                let Type::Array(elem_ty) = *self.core().ty(f.vars[d].ty) else {
                    self.internal(format!(
                        "`ArrayMapRange` without an array destination in {}",
                        f.name
                    ));
                    return;
                };
                // The element is the type argument of the array: a record or tuple held by value
                // gives a struct to the closure and a stride to the array; a type parameter that
                // became `()` after monomorphization has no representation, so the loop calls `f`
                // for each position and stores nothing (the slots stay zero).
                let elem = self.ct(elem_ty);
                let elem_c = self.cty(elem).to_owned();
                let desc = self.array_of(Some(f.vars[d].ty));
                let array = var(d);
                let lo = format!("{array}_lo");
                let hi = format!("{array}_hi");
                let fun = format!("{array}_f");
                let count = format!("{array}_n");
                let i = format!("{array}_i");
                // The count is 64-bit, as in the runtime's array functions: `hi - lo` is exact
                // there even for a range longer than `Int.MAX` (which cannot be an array anyway,
                // and is out of memory). The argument stays an `Int` by wrapping, as `i + 1`
                // does.
                let step = format!(
                    "(({elem_c} (*)(em_ref, int32_t))em_closure_fn({fun}))({fun}, \
                     (int32_t)((uint32_t){lo} + (uint32_t){i}))"
                );
                cx.w.block(|w| {
                    w.decl("int32_t", &lo, Some(&a[0]));
                    w.decl("int32_t", &hi, Some(&a[1]));
                    w.decl("em_ref", &fun, Some(&a[2]));
                    w.decl(
                        "int64_t",
                        &count,
                        Some(&format!("(int64_t){hi} - (int64_t){lo}")),
                    );
                    w.decl("int64_t", &i, Some("0"));
                    w.if_(&format!("{count} < 0"), |w| w.assign(&count, "0"));
                    w.assign(&array, &call("em_array_new", [count.clone(), desc]));
                    w.for_(
                        &format!("{i} = 0"),
                        &format!("{i} < {count}"),
                        &format!("{i}++"),
                        |w| {
                            match elem {
                                CTy::Scalar(Repr::Void) => w.stmt(&step),
                                // One element per slot, of an array that the descriptor sized.
                                CTy::Scalar(r) => {
                                    w.assign(&format!("{array}->slots[1 + {i}].{}", acc(r)), &step)
                                }
                                // The bytes of the value, one after another from slot 1.
                                CTy::Agg(_) => w.assign(
                                    &format!("(({elem_c} *)&{array}->slots[1])[{i}]"),
                                    &step,
                                ),
                            };
                            // A defect from `f` (nobody wrote it into the type) ends the loop
                            // where it happens: the elements from `i` on were never written, so
                            // the length becomes the count written. The array is the statement's
                            // destination, which a landing does not own on the defect path (a
                            // destination is not live before its own statement), so the array is
                            // released here, and the landing unwinds without it.
                            w.if_("em_defect != NULL", |w| {
                                w.assign(&format!("{array}->slots[0].l"), &i);
                                w.stmt(&call("em_drop", [array.clone()]));
                                w.stmt("break");
                            });
                        },
                    );
                });
                return;
            }
            Builtin::ArraySlice => named("em_array_slice"),
            Builtin::IntToString => named("em_int_to_string"),
            Builtin::IntParse => named("em_int_parse"),
            Builtin::IntParseI64 => named("em_int_parse_i64"),
            Builtin::IntCheckedAdd => named("em_int_checked_add"),
            Builtin::IntCheckedSub => named("em_int_checked_sub"),
            // An unsigned value is its bits (`emela_lir::repr_of`), so the bitwise operations are
            // those of the signed types, and inverting a UInt8 keeps its low 8 bits.
            Builtin::IntBitAnd
            | Builtin::Int64BitAnd
            | Builtin::UInt8BitAnd
            | Builtin::UIntBitAnd
            | Builtin::UInt64BitAnd => format!("({} & {})", a[0], a[1]),
            Builtin::IntBitOr
            | Builtin::Int64BitOr
            | Builtin::UInt8BitOr
            | Builtin::UIntBitOr
            | Builtin::UInt64BitOr => format!("({} | {})", a[0], a[1]),
            Builtin::IntBitXor
            | Builtin::Int64BitXor
            | Builtin::UInt8BitXor
            | Builtin::UIntBitXor
            | Builtin::UInt64BitXor => format!("({} ^ {})", a[0], a[1]),
            Builtin::IntBitNot
            | Builtin::Int64BitNot
            | Builtin::UIntBitNot
            | Builtin::UInt64BitNot => format!("(~{})", a[0]),
            Builtin::UInt8BitNot => format!("(~{} & 0xFF)", a[0]),
            // A constant amount below the width is the C operator: no negative amount to reject
            // and no clamping to do. Left shifts and unsigned right shifts go through the unsigned
            // type, where C defines every result.
            Builtin::IntShiftLeft if const_amount(args, 32) => {
                format!("(int32_t)((uint32_t){} << {})", a[0], a[1])
            }
            Builtin::IntShiftRight if const_amount(args, 32) => format!("({} >> {})", a[0], a[1]),
            Builtin::IntShiftRightUnsigned if const_amount(args, 32) => {
                format!("(int32_t)((uint32_t){} >> {})", a[0], a[1])
            }
            Builtin::Int64ShiftLeft if const_amount(args, 64) => {
                format!("(int64_t)((uint64_t){} << {})", a[0], a[1])
            }
            Builtin::Int64ShiftRight if const_amount(args, 64) => format!("({} >> {})", a[0], a[1]),
            Builtin::Int64ShiftRightUnsigned if const_amount(args, 64) => {
                format!("(int64_t)((uint64_t){} >> {})", a[0], a[1])
            }
            Builtin::IntShiftLeft => named("em_ishl"),
            Builtin::IntShiftRight => named("em_ishr"),
            Builtin::IntShiftRightUnsigned => named("em_iushr"),
            Builtin::Int64FromInt => format!("(int64_t){}", a[0]),
            Builtin::Int64ToString => named("em_int64_to_string"),
            Builtin::Int64ToInt => format!("(int32_t)(uint32_t)(uint64_t){}", a[0]),
            Builtin::Int64ShiftLeft => named("em_lshl"),
            Builtin::Int64ShiftRight => named("em_lshr"),
            Builtin::Int64ShiftRightUnsigned => named("em_lushr"),
            Builtin::Int64CheckedAdd => named("em_int64_checked_add"),
            Builtin::Int64CheckedSub => named("em_int64_checked_sub"),
            // A UInt8 is below 256, so shifting it left by 8 or more leaves no low bits, and
            // shifting it right as a 32-bit value fills with 0.
            Builtin::UInt8ShiftLeft => format!("(em_ishl({}, {}) & 0xFF)", a[0], a[1]),
            Builtin::UInt8ShiftRight | Builtin::UIntShiftRight => named("em_iushr"),
            Builtin::UIntShiftLeft => named("em_ishl"),
            Builtin::UInt64ShiftLeft => named("em_lshl"),
            Builtin::UInt64ShiftRight => named("em_lushr"),
            Builtin::UInt8ToInt
            | Builtin::UIntFromIntBits
            | Builtin::UIntToIntBits
            | Builtin::UInt64FromInt64Bits
            | Builtin::UInt64ToInt64Bits => format!("({})", a[0]),
            Builtin::UInt8FromInt => call("em_int_in_range", [a[0].as_str(), "0", "255"]),
            Builtin::UInt8FromIntBits => format!("({} & 0xFF)", a[0]),
            Builtin::UInt8ToString => named("em_int_to_string"),
            Builtin::UInt8Parse => call("em_uint_parse", [a[0].as_str(), "255"]),
            Builtin::UInt8CheckedAdd => named("em_uint8_checked_add"),
            Builtin::UInt8CheckedSub | Builtin::UIntCheckedSub => named("em_uint_checked_sub"),
            Builtin::UIntToInt64 | Builtin::UInt64FromUInt => {
                format!("(int64_t)(uint32_t){}", a[0])
            }
            Builtin::UIntFromInt64 => call(
                "em_int64_to_uint_in_range",
                [a[0].as_str(), "0", "4294967295LL"],
            ),
            Builtin::UIntToString => named("em_uint_to_string"),
            Builtin::UIntParse => call("em_uint_parse", [a[0].as_str(), "4294967295u"]),
            Builtin::UIntCheckedAdd => named("em_uint_checked_add"),
            Builtin::UInt64ToUInt => named("em_uint64_to_uint"),
            // Not negative as an Int64 is below 2^63 as a UInt64.
            Builtin::UInt64FromInt64 | Builtin::UInt64ToInt64 => named("em_int64_if_nonnegative"),
            Builtin::UInt64ToString => named("em_uint64_to_string"),
            Builtin::UInt64Parse => named("em_uint64_parse"),
            Builtin::UInt64CheckedAdd => named("em_uint64_checked_add"),
            Builtin::UInt64CheckedSub => named("em_uint64_checked_sub"),
            Builtin::FloatToString => named("em_float_to_string"),
            Builtin::FloatFromInt => format!("(double){}", a[0]),
            Builtin::FloatParse => named("em_float_parse"),
            Builtin::FloatFloor => named("em_float_floor"),
            Builtin::FloatCeil => named("em_float_ceil"),
            Builtin::FloatRound => named("em_float_round"),
            Builtin::FloatTruncate => named("em_float_truncate"),
            Builtin::FloatSqrt => named("em_float_sqrt"),
            Builtin::FloatToBits => named("em_float_to_bits"),
            Builtin::FloatFromBits => named("em_float_from_bits"),
            Builtin::FloatToF32Bits => named("em_float_to_f32_bits"),
            Builtin::FloatFromF32Bits => named("em_float_from_f32_bits"),
            Builtin::CellNew => {
                let Some(d) = dst else { return };
                let content = args
                    .first()
                    .map_or(Repr::Void, |o| Self::operand_repr(f, o));
                let w = match args.first() {
                    Some(o) => self.word(f, o),
                    None => "(em_word){.l = 0}".to_owned(),
                };
                let desc = if content == Repr::Ref {
                    "&em_desc_cell_ref"
                } else {
                    "&em_desc_cell_val"
                };
                cx.w.assign(&var(d), &call("em_alloc", [desc, "1"]));
                set_slot(&mut cx.w, &var(d), "0", &w);
                return;
            }
            Builtin::CellGet | Builtin::FieldGet(_) => {
                if let Some(d) = dst {
                    let r = f.vars[d].repr;
                    cx.w.assign(&var(d), &slot(&a[0], content_slot(op), r));
                    if r == Repr::Ref {
                        cx.w.stmt(&call("em_dup", [var(d)]));
                    }
                }
                return;
            }
            Builtin::CellSet | Builtin::FieldSet(_) => {
                let at = content_slot(op);
                let Some(v) = args.get(1) else { return };
                match Self::operand_repr(f, v) {
                    Repr::Ref => {
                        cx.w.block(|w| {
                            w.decl("em_ref", "old", Some(&slot(&a[0], at, Repr::Ref)));
                            w.assign(&format!("{}->slots[{at}].p", a[0]), &a[1]);
                            w.stmt("em_drop(old)");
                        });
                    }
                    Repr::Void => {}
                    r => {
                        cx.w.assign(&format!("{}->slots[{at}].{}", a[0], acc(r)), &a[1])
                    }
                }
                return;
            }
            Builtin::Panic
            | Builtin::Todo
            | Builtin::AssertFail
            | Builtin::Dbg
            | Builtin::Inspect
            | Builtin::ShowNested
            | Builtin::StringUnitAt
            | Builtin::StringSliceUnits
            | Builtin::ShowString
            | Builtin::DebugPrint => {
                self.internal(format!("builtin {op:?} left in {}", f.name));
                return;
            }
        };
        Self::assign(cx, dst, &e);
    }

    /// If `args[2]` is a scalar-only value aggregate constructed in the same sequence with at least
    /// one field copied unchanged from an earlier load of `(args[0], args[1])`, returns only the
    /// `(member, rhs)` pairs that changed so the caller can write them directly through `em_p`.
    fn partial_agg_store_fields(
        &mut self,
        f: &Function,
        cx: &Cx<'_>,
        i: usize,
        args: &[Operand],
    ) -> Option<Vec<(String, String)>> {
        let Operand::Var(arr_v) = args[0] else {
            return None;
        };
        let Operand::Var(new_v) = args[2] else {
            return None;
        };
        if self.values.index(f.vars[new_v].ty) != Some(i) {
            return None;
        }
        let field_args = cx.agg_ctors.get(&new_v)?.clone();
        let mut unchanged = vec![false; field_args.len()];
        let mut any_unchanged = false;
        for (k, fa) in field_args.iter().enumerate() {
            if let Operand::Var(fv) = fa
                && let Some(&(src_v, src_k)) = cx.agg_field_reads.get(fv)
                && src_k == k
                && self.values.index(f.vars[src_v].ty) == Some(i)
                && cx.seq_agg_loads.get(&src_v) == Some(&(arr_v, args[1].clone()))
            {
                unchanged[k] = true;
                any_unchanged = true;
            }
        }
        if !any_unchanged {
            return None;
        }
        Some(
            field_args
                .iter()
                .enumerate()
                .filter(|&(k, _)| !unchanged[k])
                .map(|(k, fa)| {
                    let member = self.values.get(i).member(k).to_owned();
                    let rhs = self.operand(fa);
                    (member, rhs)
                })
                .collect(),
        )
    }
}

/// Whether the shift amount (the second argument) is a constant from 0 to below `width`.
fn const_amount(args: &[Operand], width: i32) -> bool {
    matches!(args.get(1), Some(Operand::Const(Const::Int(by))) if (0..width).contains(by))
}

/// The slot that holds what `op` reads or writes: that of a cell, or that of the field of a record.
fn content_slot(op: Builtin) -> usize {
    match op {
        Builtin::FieldGet(i) | Builtin::FieldSet(i) => usize::from(i),
        _ => 0,
    }
}
