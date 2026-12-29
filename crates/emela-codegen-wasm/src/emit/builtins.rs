//! Lowering of the `Builtin` operations.

use super::*;

use emela_core::Builtin;

impl<'m> Builder<'m> {
    pub(super) fn builtin(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        op: Builtin,
        args: &[Operand],
    ) {
        use Builtin::*;
        match op {
            StringLength => {
                self.operand(cx, ins, &args[0]);
                let f = self.rt("str_grapheme_count");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::I32);
            }
            StringByteSize | BytesSize => {
                self.operand(cx, ins, &args[0]);
                ins.i32_load(mem(HDR, 4));
                self.assign(cx, ins, dst, Repr::I32);
            }
            StringAppend => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_append");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            StringContains => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_contains");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::I32);
            }
            StringStartsWith => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_starts_with");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::I32);
            }
            StringEndsWith => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_ends_with");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::I32);
            }
            StringSplit => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_split");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            StringJoin => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_join");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            StringTrim => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_trim");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            StringChars => {
                self.operand(cx, ins, &args[0]);
                let f = self.rt("str_grapheme_chars");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            StringCodePoints => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("str_code_points");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            // `runtime/text/ascii.rs`, a trimmable module: the body is only emitted for a program that
            // changes ASCII case.
            StringAsciiLower | StringAsciiUpper => {
                self.operand(cx, ins, &args[0]);
                let name = match op {
                    StringAsciiLower => "str_ascii_lower",
                    _ => "str_ascii_upper",
                };
                let f = self.rt(name);
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            // The builtins that return `Option[A]`: the runtime builds the `Some` from the
            // descriptor and gives back the static `None`.
            IntParse => self.option_call(cx, ins, dst, args, "int_parse"),
            IntParseI64 => {
                self.operand(cx, ins, &args[0]);
                let f = self.rt("int_parse_i64");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::I64);
            }
            IntCheckedAdd => self.option_call(cx, ins, dst, args, "int_checked_add"),
            StringFromCodePoint => self.option_call(cx, ins, dst, args, "from_code_point"),
            // A Bytes is a string object whose bytes need not be UTF-8 (`runtime/text/bytes.rs`).
            // `BytesSize` is lowered with `StringByteSize` above.
            BytesFromList => self.option_call(cx, ins, dst, args, "bytes_from_list"),
            BytesGet => self.option_call(cx, ins, dst, args, "bytes_get"),
            // The Core IR fusion of `Option.or` and of a `match` on `Bytes.get(b, i)`.
            BytesGetOr => {
                // Unsigned, so a negative index is above every size too.
                self.operand(cx, ins, &args[1]);
                self.operand(cx, ins, &args[0]);
                ins.i32_load(mem(HDR, 4));
                ins.i32_lt_u();
                ins.if_(BlockType::Result(ValType::I32));
                self.operand(cx, ins, &args[0]);
                self.operand(cx, ins, &args[1]);
                ins.i32_add();
                ins.i32_load8_u(mem(HDR + 4, 1));
                ins.else_();
                self.operand(cx, ins, &args[2]);
                ins.end();
                self.assign(cx, ins, dst, Repr::I32);
            }
            BytesLoadUnchecked => {
                self.operand(cx, ins, &args[0]);
                self.operand(cx, ins, &args[1]);
                ins.i32_add();
                ins.i32_load8_u(mem(HDR + 4, 1));
                self.assign(cx, ins, dst, Repr::I32);
            }
            BytesToList | BytesSlice | BytesConcat => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let name = match op {
                    BytesToList => "bytes_to_list",
                    BytesSlice => "bytes_slice",
                    _ => "bytes_concat",
                };
                let f = self.rt(name);
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            // The same object, owned once more (arguments are borrowed and results owned).
            BytesEncodeUtf8 | BytesDecodeValidUtf8 => {
                if let Operand::Var(v) = &args[0] {
                    self.dup(cx, ins, *v);
                }
                self.operand(cx, ins, &args[0]);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            // Arrays (`runtime/array.rs`). The functions that make an array from lists are given
            // its descriptor, which says whether the elements are references and their stride.
            ArrayFromList | ArrayConcat => {
                let Some(d) = dst else {
                    self.internal(format!("array without a destination in {}", cx.f.name));
                    return;
                };
                let ty = cx.f.vars[d].ty;
                let agg = op == ArrayFromList && self.inline_array_elem(ty).is_some();
                let desc = self.array_desc(ty);
                self.operand(cx, ins, &args[0]);
                ins.i32_const(desc as i32);
                let f = self.rt(match (op, agg) {
                    (ArrayFromList, true) => "array_from_list_agg",
                    (ArrayFromList, false) => "array_from_list",
                    _ => "array_concat",
                });
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            // The value goes as an 8-byte word, or as a box whose slots are copied. A value held in
            // locals is boxed for the call, and that box is released after it.
            ArrayFill => {
                let Some(d) = dst else {
                    self.internal(format!("array without a destination in {}", cx.f.name));
                    return;
                };
                let ty = cx.f.vars[d].ty;
                let agg = self.inline_array_elem(ty).is_some();
                let desc = self.array_desc(ty);
                // A `()` has no representation and is not among the arguments.
                let (value, count) = match args {
                    [value, count] => (Some(value), count),
                    _ => (None, &args[0]),
                };
                let mut temporary = None;
                match value {
                    Some(Operand::Var(v)) if cx.aggregate(*v).is_some() => {
                        self.box_value(cx, ins, *v);
                        if !agg {
                            ins.i64_extend_i32_u();
                        }
                        temporary = cx.box_ref;
                    }
                    Some(value) if agg => self.operand(cx, ins, value),
                    _ => self.word(cx, ins, value),
                }
                self.operand(cx, ins, count);
                ins.i32_const(desc as i32);
                let f = self.rt(if agg { "array_fill_agg" } else { "array_fill" });
                ins.call(f);
                if let Some(value) = temporary {
                    ins.local_get(value);
                    let drop = self.rt("drop");
                    ins.call(drop);
                }
                self.assign(cx, ins, dst, Repr::Ref);
            }
            ArrayToList => {
                if dst.is_none() {
                    self.internal(format!("array without a destination in {}", cx.f.name));
                    return;
                }
                // A list head is a reference, so an inline element is boxed per element by
                // `array_to_list_agg`; E2 step 3 does not inline this read.
                let (elem_ref, elem_desc) = match &args[0] {
                    Operand::Var(v) => {
                        let ty = cx.f.vars[*v].ty;
                        (
                            self.array_elem_repr(ty) == Repr::Ref,
                            self.inline_array_elem_desc(ty),
                        )
                    }
                    Operand::Const(_) => (false, None),
                };
                let cons = if elem_ref {
                    self.cons_ref_desc
                } else {
                    self.cons_val_desc
                };
                self.operand(cx, ins, &args[0]);
                ins.i32_const(cons as i32);
                if let Some(elem) = elem_desc {
                    ins.i32_const(elem as i32);
                    let f = self.rt("array_to_list_agg");
                    ins.call(f);
                } else {
                    let f = self.rt("array_to_list");
                    ins.call(f);
                }
                self.assign(cx, ins, dst, Repr::Ref);
            }
            ArraySize => {
                self.operand(cx, ins, &args[0]);
                ins.i32_load(mem(HDR, 4));
                self.assign(cx, ins, dst, Repr::I32);
            }
            ArrayGet => {
                let Some(d) = dst else {
                    self.internal(format!("`ArrayGet` without a destination in {}", cx.f.name));
                    return;
                };
                let array_ty = match &args[0] {
                    Operand::Var(v) => cx.f.vars[*v].ty,
                    Operand::Const(_) => {
                        self.internal(format!("`ArrayGet` of a constant in {}", cx.f.name));
                        return;
                    }
                };
                let Some(elem) = self.inline_array_elem_desc(array_ty) else {
                    self.option_call(cx, ins, dst, args, "array_get");
                    return;
                };
                let Some((some, none, _)) = self.option_parts(cx.f.vars[d].ty) else {
                    self.internal(format!(
                        "`array_get` does not return an Option in {}",
                        cx.f.name
                    ));
                    return;
                };
                // `Option[A]` has two variants, so it has no by-value form: the `Some` cell holds
                // its payload as one reference. Even an inline element is therefore copied into
                // a new box before the cell is made (E2 step 3 leaves this read boxed).
                for a in args {
                    self.operand(cx, ins, a);
                }
                ins.i32_const(elem as i32);
                ins.i32_const(some as i32);
                ins.i32_const(none as i32);
                let f = self.rt("array_get_agg");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            // The Core IR fusion of `Option.or(Array.get(a, i), d)`: the element when `i` is in
            // range, `d` (evaluated before) otherwise. As everywhere, a reference result is owned
            // once more, so it is duped here whether it comes from the array or from `d`.
            ArrayGetOr => {
                let Some(dst) = dst else {
                    self.internal(format!(
                        "`ArrayGetOr` without a destination in {}",
                        cx.f.name
                    ));
                    return;
                };
                let repr = self.repr(cx.f.vars[dst].ty);
                if repr == Repr::Void {
                    self.internal(format!("`ArrayGetOr` of () in {}", cx.f.name));
                    return;
                }
                // A value held in locals is unboxed from the boxed element or read leaf by leaf
                // from the inline element (E1 step 5).
                if cx.aggregate(dst).is_some() {
                    self.array_get_or_value(cx, ins, dst, args);
                    return;
                }
                if let Operand::Var(v) = &args[0]
                    && let Some(elem) = self.inline_array_elem_desc(cx.f.vars[*v].ty)
                {
                    self.operand(cx, ins, &args[0]);
                    self.operand(cx, ins, &args[1]);
                    self.operand(cx, ins, &args[2]);
                    ins.i32_const(elem as i32);
                    let f = self.rt("array_get_or_agg");
                    ins.call(f);
                    self.assign(cx, ins, Some(dst), Repr::Ref);
                    return;
                }
                // Unsigned, so a negative index is above every length too.
                self.operand(cx, ins, &args[1]);
                self.operand(cx, ins, &args[0]);
                ins.i32_load(mem(HDR, 4));
                ins.i32_lt_u();
                ins.if_(BlockType::Result(val(repr)));
                self.array_element(cx, ins, &args[0], &args[1], repr);
                ins.else_();
                self.operand(cx, ins, &args[2]);
                if repr == Repr::Ref {
                    // `d` is borrowed; the result is owned once more.
                    let tmp = cx.scratch(Repr::Ref, 0);
                    ins.local_tee(tmp);
                    if !matches!(&args[2], Operand::Const(_))
                        && !matches!(&args[2], Operand::Var(v) if cx.static_vars.contains_key(v))
                    {
                        Self::dup_local(ins, tmp, cx.scratch(Repr::I32, 0));
                    }
                }
                ins.end();
                self.assign(cx, ins, Some(dst), repr);
            }
            // The Core IR fusion of `match Array.get(a, i)`: the arms' bounds test has picked the
            // element, so there is no check here. It is owned once more.
            ArrayLoadUnchecked => {
                let Some(dst) = dst else {
                    self.internal(format!(
                        "`ArrayLoadUnchecked` without a destination in {}",
                        cx.f.name
                    ));
                    return;
                };
                let repr = self.repr(cx.f.vars[dst].ty);
                if repr == Repr::Void {
                    self.internal(format!("`ArrayLoadUnchecked` of () in {}", cx.f.name));
                    return;
                }
                if cx.aggregate(dst).is_some() {
                    self.array_load_value(cx, ins, dst, args);
                    return;
                }
                if let Operand::Var(v) = &args[0]
                    && let Some(elem) = self.inline_array_elem_desc(cx.f.vars[*v].ty)
                {
                    self.operand(cx, ins, &args[0]);
                    self.operand(cx, ins, &args[1]);
                    ins.i32_const(elem as i32);
                    let f = self.rt("array_load_unchecked_agg");
                    ins.call(f);
                    self.assign(cx, ins, Some(dst), Repr::Ref);
                    return;
                }
                self.array_element(cx, ins, &args[0], &args[1], repr);
                self.assign(cx, ins, Some(dst), repr);
            }
            // The Core IR fusion of `Array.from_list(List.map(List.range(lo, hi), f))`: one array,
            // filled by calling `f` with each position from `lo`. `f` is pure and takes one `Int`,
            // so the indirect call is the closure and that value and returns the element's
            // representation. An element is stored only after `f` returns it, and a defect from
            // `f` ends the loop at the first one, shortens the array to the elements already
            // written and releases it: nothing else releases the destination of a statement that
            // defects, because a destination is not live before its own statement.
            ArrayMapRange => {
                let Some(dst) = dst else {
                    self.internal(format!(
                        "`ArrayMapRange` without a destination in {}",
                        cx.f.name
                    ));
                    return;
                };
                // A type parameter can become `()` after monomorphization: its elements have no
                // representation, so the loop calls `f` for each position and stores nothing.
                let elem = self.array_elem_repr(cx.f.vars[dst].ty);
                let inline = self.inline_array_elem(cx.f.vars[dst].ty);
                let Operand::Var(fun) = &args[2] else {
                    self.internal(format!("a closure that is not a value in {}", cx.f.name));
                    return;
                };
                let fun = cx.local(*fun);
                let out = cx.local(dst);
                let desc = self.array_desc(cx.f.vars[dst].ty);
                // The count goes to `array_new` in 64 bits: `hi - lo` is up to 2^32, which an i32
                // would wrap to a negative count (and so to a tiny array). The position in the
                // array (0-based) is an i32, and the loop reads the count from the array's length.
                let count = cx.scratch(Repr::I64, 0);
                let at = cx.scratch(Repr::I32, 0);
                self.operand(cx, ins, &args[1]);
                ins.i64_extend_i32_s();
                self.operand(cx, ins, &args[0]);
                ins.i64_extend_i32_s();
                ins.i64_sub();
                ins.local_set(count);
                ins.local_get(count);
                ins.i64_const(0);
                ins.i64_lt_s();
                ins.if_(BlockType::Result(ValType::I64));
                ins.i64_const(0);
                ins.else_();
                ins.local_get(count);
                ins.end();
                ins.i32_const(desc as i32);
                let new = self.rt("array_new");
                ins.call(new);
                ins.local_set(out);
                ins.i32_const(0);
                ins.local_set(at);
                ins.block(BlockType::Empty);
                ins.loop_(BlockType::Empty);
                ins.local_get(at);
                ins.local_get(out);
                ins.i32_load(mem(HDR, 4));
                ins.i32_ge_u();
                ins.br_if(1);
                // The address of element `at`.
                if inline.is_none() {
                    ins.local_get(out);
                    ins.i32_const((HDR + 8) as i32);
                    ins.i32_add();
                    ins.local_get(at);
                    ins.i32_const(3);
                    ins.i32_shl();
                    ins.i32_add();
                }
                // `f(lo + at)`: the closure, its argument, then the function's table index.
                let leaves = match self.core().ty(cx.f.vars[dst].ty) {
                    Type::Array(t) => self.leaves(*t).map(|l| (*t, l.to_vec())),
                    _ => None,
                };
                let ty = match &leaves {
                    Some((_, leaves)) => {
                        let results = leaves.iter().map(|&r| val(r)).collect();
                        self.ty(vec![val(Repr::Ref), val(Repr::I32)], results)
                    }
                    None => self.call_ty(&[Repr::Ref, Repr::I32], elem),
                };
                ins.local_get(fun);
                self.operand(cx, ins, &args[0]);
                ins.local_get(at);
                ins.i32_add();
                ins.local_get(fun);
                ins.i32_load(mem(HDR, 4));
                ins.call_indirect(0, ty);
                // A result held by value comes back as its leaves: box them, so that the element
                // is one reference as below. The box is released with the array on a defect, since
                // the array never gets it.
                let result_box =
                    leaves.and_then(|(t, leaves)| self.box_leaves(cx, ins, t, &leaves));
                if let Some(layout) = &inline {
                    // The closure returns a box of the element. Keep it while a defect is
                    // checked (a defect returns 0, which must not be dereferenced), copy its
                    // slots into the inline element, and release the box.
                    let slots = layout.slots() as u32;
                    let boxed = cx.scratch(Repr::Ref, 0);
                    ins.local_set(boxed);
                    ins.global_get(G_DEFECT);
                    ins.if_(BlockType::Empty);
                    ins.local_get(out);
                    ins.local_get(at);
                    ins.i32_store(mem(HDR, 4));
                    let drop = self.rt("drop");
                    if let Some(b) = result_box {
                        ins.local_get(b);
                        ins.call(drop);
                    }
                    ins.local_get(out);
                    ins.call(drop);
                    ins.br(2);
                    ins.end();
                    super::runtime::array::elem_at(ins, out, at);
                    ins.local_get(boxed);
                    ins.i32_const(HDR as i32);
                    ins.i32_add();
                    ins.i32_const((slots * 8) as i32);
                    ins.memory_copy(0, 0);
                    ins.local_get(boxed);
                    let drop = self.rt("drop");
                    ins.call(drop);
                } else {
                    match elem {
                        Repr::I32 | Repr::Ref => {
                            ins.i32_store(mem(0, 4));
                        }
                        Repr::I64 => {
                            ins.i64_store(mem(0, 8));
                        }
                        Repr::F64 => {
                            ins.f64_store(mem(0, 8));
                        }
                        Repr::Void => {}
                    }
                    // A defect from `f` (nobody wrote it into the type) ends the loop where it
                    // happens: the elements from `at` on were never written, so the length becomes
                    // the count written. The array is the statement's destination, which a landing
                    // does not own on the defect path (a destination is not live before its own
                    // statement), so the array is released here, and the landing unwinds without it.
                    // `br 2` leaves the `if`, the loop and the block around it.
                    ins.global_get(G_DEFECT);
                    ins.if_(BlockType::Empty);
                    ins.local_get(out);
                    ins.local_get(at);
                    ins.i32_store(mem(HDR, 4));
                    let drop = self.rt("drop");
                    if let Some(b) = result_box {
                        ins.local_get(b);
                        ins.call(drop);
                    }
                    ins.local_get(out);
                    ins.call(drop);
                    ins.br(2);
                    ins.end();
                }
                ins.local_get(at);
                ins.i32_const(1);
                ins.i32_add();
                ins.local_set(at);
                ins.br(0);
                ins.end();
                ins.end();
            }
            // The position is in range and nothing else holds the array (`array_loops` in the low
            // IR), so this is the store alone. Handles 1-word numbers, inline value-aggregates
            // (writing each leaf directly without boxing), and boxed reference-free aggregates.
            ArrayStoreUnchecked => {
                let inline = match &args[0] {
                    Operand::Var(v) => self.inline_array_elem(cx.f.vars[*v].ty),
                    Operand::Const(_) => None,
                };
                if let Some(layout) = inline {
                    let slots = layout.slots();
                    let base = cx.scratch(Repr::I32, 0);
                    self.operand(cx, ins, &args[0]);
                    ins.i32_const((HDR + 8) as i32);
                    ins.i32_add();
                    self.operand(cx, ins, &args[1]);
                    ins.i32_const((slots * 8) as i32);
                    ins.i32_mul();
                    ins.i32_add();
                    ins.local_set(base);
                    if let Operand::Var(v) = &args[2]
                        && cx.aggregate(*v).is_some()
                    {
                        let leaves = match self.leaves(cx.f.vars[*v].ty) {
                            Some(leaves) => leaves.to_vec(),
                            None => {
                                self.internal(format!(
                                    "an inline store has no layout in {}",
                                    cx.f.name
                                ));
                                return;
                            }
                        };
                        for (k, &r) in leaves.iter().enumerate() {
                            ins.local_get(base);
                            ins.local_get(cx.leaf(*v, k as u32));
                            Self::store_mem(ins, k as u32 * 8, r);
                        }
                    } else {
                        // Boxed value: copy each 8-byte slot into the inline array slot.
                        let src = cx.scratch(Repr::Ref, 0);
                        self.operand(cx, ins, &args[2]);
                        ins.local_set(src);
                        for k in 0..slots {
                            ins.local_get(base);
                            ins.local_get(src);
                            ins.i64_load(mem(HDR + k as u32 * 8, 8));
                            ins.i64_store(mem(k as u32 * 8, 8));
                        }
                    }
                    self.operand(cx, ins, &args[0]);
                    self.assign(cx, ins, dst, Repr::Ref);
                    return;
                }
                let repr = Self::operand_repr(cx.f, &args[2]);
                if repr == Repr::Ref {
                    // Dup the new value first (while scratch locals are free), unless boxing or
                    // static; `old_ref` may alias the new value, so dup must precede drop.
                    let is_agg = matches!(&args[2], Operand::Var(v) if cx.aggregate(*v).is_some());
                    if !is_agg && let Operand::Var(v) = &args[2] {
                        self.dup(cx, ins, *v);
                    }
                    let slot_addr = cx.scratch(Repr::Ref, 0);
                    let old_ref = cx.scratch(Repr::I32, 0);
                    self.operand(cx, ins, &args[0]);
                    self.operand(cx, ins, &args[1]);
                    ins.i32_const(3);
                    ins.i32_shl();
                    ins.i32_add();
                    ins.local_tee(slot_addr);
                    ins.i32_load(mem(HDR + 8, 4));
                    ins.local_set(old_ref);
                    if let Operand::Var(v) = &args[2]
                        && is_agg
                    {
                        ins.local_get(slot_addr);
                        self.box_value(cx, ins, *v);
                        ins.i32_store(mem(HDR + 8, 4));
                    } else {
                        ins.local_get(slot_addr);
                        self.operand(cx, ins, &args[2]);
                        ins.i32_store(mem(HDR + 8, 4));
                    }
                    ins.local_get(old_ref);
                    let drop = self.rt("drop");
                    ins.call(drop);
                    self.operand(cx, ins, &args[0]);
                    self.assign(cx, ins, dst, Repr::Ref);
                    return;
                }
                let off = if let Some(k) = cx.const_i32(&args[1])
                    && (0..(1 << 28)).contains(&k)
                {
                    self.operand(cx, ins, &args[0]);
                    HDR + 8 + (k as u32) * 8
                } else {
                    self.operand(cx, ins, &args[0]);
                    self.operand(cx, ins, &args[1]);
                    ins.i32_const(3);
                    ins.i32_shl();
                    ins.i32_add();
                    HDR + 8
                };
                self.operand(cx, ins, &args[2]);
                match repr {
                    Repr::I32 => {
                        ins.i32_store(mem(off, 4));
                    }
                    Repr::I64 => {
                        ins.i64_store(mem(off, 8));
                    }
                    Repr::F64 => {
                        ins.f64_store(mem(off, 8));
                    }
                    Repr::Ref | Repr::Void => {
                        let name = &cx.f.name;
                        self.internal(format!("an unchecked store of a `{repr}` in {name}"));
                        return;
                    }
                }
                self.operand(cx, ins, &args[0]);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            // Consumes the array (`heap::rc`); the value goes as an 8-byte word.
            ArraySet => {
                // A `()` has no representation and is not among the arguments; its word is 0.
                let value = args.get(2);
                let agg = match &args[0] {
                    Operand::Var(v) => self.inline_array_elem(cx.f.vars[*v].ty).is_some(),
                    Operand::Const(_) => false,
                };
                // A value held in locals is boxed for the call and the box is released after it;
                // the array keeps its own reference (`array_set` dups it) or copies the slots
                // (`array_set_agg`).
                let boxed = match value {
                    Some(Operand::Var(v)) => cx.aggregate(*v).is_some(),
                    Some(Operand::Const(_)) | None => false,
                };
                // Inline fast path for uniquely owned 1-word scalar arrays (`rc == 1 && (u32)i < len`):
                // writes directly in place without calling `$array_set`, matching C's `em_array_owned_at`.
                if !agg
                    && !boxed
                    && dst.is_some()
                    && let Operand::Var(arr) = &args[0]
                    && let Some(val_op) = value
                {
                    let elem = self.array_elem_repr(cx.f.vars[*arr].ty);
                    if matches!(elem, Repr::I32 | Repr::I64 | Repr::F64)
                        && Self::operand_repr(cx.f, val_op) == elem
                    {
                        self.operand(cx, ins, &args[0]);
                        ins.i32_load(mem(0, 4));
                        ins.i32_const(1);
                        ins.i32_eq();
                        self.operand(cx, ins, &args[1]);
                        self.operand(cx, ins, &args[0]);
                        ins.i32_load(mem(HDR, 4));
                        ins.i32_lt_u();
                        ins.i32_and();
                        ins.if_(BlockType::Result(ValType::I32));
                        let off = if let Some(k) = cx.const_i32(&args[1])
                            && (0..(1 << 28)).contains(&k)
                        {
                            self.operand(cx, ins, &args[0]);
                            HDR + 8 + (k as u32) * 8
                        } else {
                            self.operand(cx, ins, &args[0]);
                            self.operand(cx, ins, &args[1]);
                            ins.i32_const(3);
                            ins.i32_shl();
                            ins.i32_add();
                            HDR + 8
                        };
                        self.operand(cx, ins, val_op);
                        Self::store_mem(ins, off, elem);
                        self.operand(cx, ins, &args[0]);
                        ins.else_();
                        self.operand(cx, ins, &args[0]);
                        self.operand(cx, ins, &args[1]);
                        self.word(cx, ins, Some(val_op));
                        let f = self.rt("array_set");
                        ins.call(f);
                        ins.end();
                        self.assign(cx, ins, dst, Repr::Ref);
                        return;
                    }
                }
                self.operand(cx, ins, &args[0]);
                self.operand(cx, ins, &args[1]);
                if boxed {
                    let Some(Operand::Var(v)) = value else {
                        unreachable!()
                    };
                    let v = *v;
                    self.box_value(cx, ins, v);
                    if agg {
                        let f = self.rt("array_set_agg");
                        ins.call(f);
                    } else {
                        ins.i64_extend_i32_u();
                        let f = self.rt("array_set");
                        ins.call(f);
                    }
                    // The call leaves the array on the stack; release the temporary box.
                    let Some(box_ref) = cx.box_ref else {
                        self.internal(format!("no box local in {}", cx.f.name));
                        return;
                    };
                    ins.local_get(box_ref);
                    let drop = self.rt("drop");
                    ins.call(drop);
                    self.assign(cx, ins, dst, Repr::Ref);
                    return;
                }
                if agg {
                    // The value stays a reference in the IR; its box's slots are copied into
                    // the inline element, so the caller keeps its own reference.
                    self.operand(cx, ins, &args[2]);
                    let f = self.rt("array_set_agg");
                    ins.call(f);
                    self.assign(cx, ins, dst, Repr::Ref);
                    return;
                }
                self.word(cx, ins, value);
                let f = self.rt("array_set");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            ArraySwap => {
                let agg = match &args[0] {
                    Operand::Var(v) => self.inline_array_elem(cx.f.vars[*v].ty).is_some(),
                    Operand::Const(_) => false,
                };
                if !agg && dst.is_some() {
                    // Inline fast-path for uniquely owned 1-word arrays (scalars or references):
                    // loads `a.len` once, folds constant indices into memory offsets, and swaps
                    // on the Wasm operand stack without an `i64` scratch local.
                    let pa = cx.scratch(Repr::Ref, 0);
                    let len_or_pb = cx.scratch(Repr::I32, 0);
                    self.operand(cx, ins, &args[0]);
                    ins.i32_load(mem(0, 4));
                    ins.i32_const(1);
                    ins.i32_eq();
                    self.operand(cx, ins, &args[1]);
                    self.operand(cx, ins, &args[0]);
                    ins.i32_load(mem(HDR, 4));
                    ins.local_tee(len_or_pb);
                    ins.i32_lt_u();
                    ins.i32_and();
                    self.operand(cx, ins, &args[2]);
                    ins.local_get(len_or_pb);
                    ins.i32_lt_u();
                    ins.i32_and();
                    ins.if_(BlockType::Result(ValType::I32));
                    let ki = cx
                        .const_i32(&args[1])
                        .filter(|&k| (0..(1 << 28)).contains(&k));
                    let kj = cx
                        .const_i32(&args[2])
                        .filter(|&k| (0..(1 << 28)).contains(&k));
                    if ki.is_none() || ki != kj {
                        let off_b = match kj {
                            Some(k) => {
                                self.operand(cx, ins, &args[0]);
                                HDR + 8 + (k as u32) * 8
                            }
                            None => {
                                self.operand(cx, ins, &args[0]);
                                self.operand(cx, ins, &args[2]);
                                ins.i32_const(3);
                                ins.i32_shl();
                                ins.i32_add();
                                ins.local_tee(len_or_pb);
                                HDR + 8
                            }
                        };
                        let off_a = match ki {
                            Some(k) => {
                                self.operand(cx, ins, &args[0]);
                                HDR + 8 + (k as u32) * 8
                            }
                            None => {
                                self.operand(cx, ins, &args[0]);
                                self.operand(cx, ins, &args[1]);
                                ins.i32_const(3);
                                ins.i32_shl();
                                ins.i32_add();
                                ins.local_tee(pa);
                                HDR + 8
                            }
                        };
                        // Stack: [addr_b, addr_a] -> load val_a -> push addr_a, addr_b -> load val_b
                        // -> store val_b into *addr_a -> store val_a into *addr_b.
                        ins.i64_load(mem(off_a, 8));
                        if ki.is_some() {
                            self.operand(cx, ins, &args[0]);
                        } else {
                            ins.local_get(pa);
                        }
                        if kj.is_some() {
                            self.operand(cx, ins, &args[0]);
                        } else {
                            ins.local_get(len_or_pb);
                        }
                        ins.i64_load(mem(off_b, 8));
                        ins.i64_store(mem(off_a, 8));
                        ins.i64_store(mem(off_b, 8));
                    }
                    self.operand(cx, ins, &args[0]);
                    ins.else_();
                    for a in args {
                        self.operand(cx, ins, a);
                    }
                    let f = self.rt("array_swap");
                    ins.call(f);
                    ins.end();
                    self.assign(cx, ins, dst, Repr::Ref);
                    return;
                }
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("array_swap");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            ArraySlice => {
                for a in args {
                    self.operand(cx, ins, a);
                }
                let f = self.rt("array_slice");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            IntToString => {
                self.operand(cx, ins, &args[0]);
                let f = self.rt("int_to_string");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            FloatToString => {
                self.operand(cx, ins, &args[0]);
                let f = self.rt("float_to_string");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            FloatParse => self.option_call(cx, ins, dst, args, "float_parse"),
            FloatFloor | FloatCeil | FloatRound | FloatTruncate => {
                self.operand(cx, ins, &args[0]);
                let name = match op {
                    FloatFloor => "float_floor",
                    FloatCeil => "float_ceil",
                    FloatRound => "float_round",
                    _ => "float_truncate",
                };
                let f = self.rt(name);
                ins.call(f);
                self.assign(cx, ins, dst, Repr::I32);
            }
            Int64ToString => {
                self.operand(cx, ins, &args[0]);
                let f = self.rt("int64_to_string");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            IntBitAnd | Int64BitAnd => self.bit(ins, dst, args, cx, "and"),
            IntBitOr | Int64BitOr => self.bit(ins, dst, args, cx, "or"),
            IntBitXor | Int64BitXor => self.bit(ins, dst, args, cx, "xor"),
            IntBitNot => {
                self.operand(cx, ins, &args[0]);
                ins.i32_const(-1);
                ins.i32_xor();
                self.assign(cx, ins, dst, Repr::I32);
            }
            Int64BitNot => {
                self.operand(cx, ins, &args[0]);
                ins.i64_const(-1);
                ins.i64_xor();
                self.assign(cx, ins, dst, Repr::I64);
            }
            IntShiftLeft => self.shift(cx, ins, dst, args, "ishl"),
            IntShiftRight => self.shift(cx, ins, dst, args, "ishr"),
            IntShiftRightUnsigned => self.shift(cx, ins, dst, args, "iushr"),
            Int64ShiftLeft => self.shift64(cx, ins, dst, args, "lshl"),
            Int64ShiftRight => self.shift64(cx, ins, dst, args, "lshr"),
            Int64ShiftRightUnsigned => self.shift64(cx, ins, dst, args, "lushr"),
            Int64FromInt => {
                self.operand(cx, ins, &args[0]);
                ins.i64_extend_i32_s();
                self.assign(cx, ins, dst, Repr::I64);
            }
            Int64ToInt => {
                self.operand(cx, ins, &args[0]);
                ins.i32_wrap_i64();
                self.assign(cx, ins, dst, Repr::I32);
            }
            // The checked arithmetic and the conversions that give an Option compute whether the
            // result is in range and the result, then build the Option (`runtime/number/
            // unsigned.rs`). An unsigned value is its bits (`emela_lir::repr_of`).
            IntCheckedSub => {
                let r = cx.scratch(Repr::I64, 0);
                self.operand(cx, ins, &args[0]);
                ins.i64_extend_i32_s();
                self.operand(cx, ins, &args[1]);
                ins.i64_extend_i32_s();
                ins.i64_sub();
                ins.local_set(r);
                self.option_of(cx, ins, dst, Repr::I32, |_, _, ins| {
                    // In the range of Int exactly when `r - i32::MIN` is below 2^32 as unsigned.
                    ins.local_get(r);
                    ins.i64_const(1 << 31);
                    ins.i64_add();
                    ins.i64_const(u32::MAX as i64);
                    ins.i64_le_u();
                    ins.local_get(r);
                    ins.i32_wrap_i64();
                });
            }
            Int64CheckedAdd | Int64CheckedSub => {
                let r = cx.scratch(Repr::I64, 0);
                self.operand(cx, ins, &args[0]);
                self.operand(cx, ins, &args[1]);
                if op == Int64CheckedAdd {
                    ins.i64_add();
                } else {
                    ins.i64_sub();
                }
                ins.local_set(r);
                self.option_of(cx, ins, dst, Repr::I64, |b, cx, ins| {
                    // Two's complement overflows when the sign of the result is wrong: for
                    // `a + b`, when it differs from both; for `a - b`, when `a` and `b` differ in
                    // sign and the result differs from `a`.
                    b.operand(cx, ins, &args[0]);
                    ins.local_get(r);
                    ins.i64_xor();
                    if op == Int64CheckedAdd {
                        b.operand(cx, ins, &args[1]);
                        ins.local_get(r);
                    } else {
                        b.operand(cx, ins, &args[0]);
                        b.operand(cx, ins, &args[1]);
                    }
                    ins.i64_xor();
                    ins.i64_and();
                    ins.i64_const(0);
                    ins.i64_ge_s();
                    ins.local_get(r);
                });
            }
            UInt8ToInt | UIntFromIntBits | UIntToIntBits => {
                self.operand(cx, ins, &args[0]);
                self.assign(cx, ins, dst, Repr::I32);
            }
            UInt64FromInt64Bits | UInt64ToInt64Bits => {
                self.operand(cx, ins, &args[0]);
                self.assign(cx, ins, dst, Repr::I64);
            }
            UInt8FromIntBits => {
                self.operand(cx, ins, &args[0]);
                ins.i32_const(0xFF);
                ins.i32_and();
                self.assign(cx, ins, dst, Repr::I32);
            }
            UIntToInt64 | UInt64FromUInt => {
                self.operand(cx, ins, &args[0]);
                ins.i64_extend_i32_u();
                self.assign(cx, ins, dst, Repr::I64);
            }
            UInt8FromInt => self.option_of(cx, ins, dst, Repr::I32, |b, cx, ins| {
                b.operand(cx, ins, &args[0]);
                ins.i32_const(0xFF);
                ins.i32_le_u();
                b.operand(cx, ins, &args[0]);
            }),
            UIntFromInt64 | UInt64ToUInt => {
                self.option_of(cx, ins, dst, Repr::I32, |b, cx, ins| {
                    b.operand(cx, ins, &args[0]);
                    ins.i64_const(u32::MAX as i64);
                    ins.i64_le_u();
                    b.operand(cx, ins, &args[0]);
                    ins.i32_wrap_i64();
                })
            }
            // Not negative as an Int64 is below 2^63 as a UInt64.
            UInt64FromInt64 | UInt64ToInt64 => {
                self.option_of(cx, ins, dst, Repr::I64, |b, cx, ins| {
                    b.operand(cx, ins, &args[0]);
                    ins.i64_const(0);
                    ins.i64_ge_s();
                    b.operand(cx, ins, &args[0]);
                })
            }
            UInt8CheckedAdd => {
                let r = cx.scratch(Repr::I32, 0);
                self.operand(cx, ins, &args[0]);
                self.operand(cx, ins, &args[1]);
                ins.i32_add();
                ins.local_set(r);
                self.option_of(cx, ins, dst, Repr::I32, |_, _, ins| {
                    ins.local_get(r);
                    ins.i32_const(0xFF);
                    ins.i32_le_u();
                    ins.local_get(r);
                });
            }
            UIntCheckedAdd | UInt64CheckedAdd => {
                let wide = op == UInt64CheckedAdd;
                let repr = if wide { Repr::I64 } else { Repr::I32 };
                let r = cx.scratch(repr, 0);
                self.operand(cx, ins, &args[0]);
                self.operand(cx, ins, &args[1]);
                if wide {
                    ins.i64_add();
                } else {
                    ins.i32_add();
                }
                ins.local_set(r);
                // The sum wrapped exactly when it is below an operand.
                self.option_of(cx, ins, dst, repr, |b, cx, ins| {
                    ins.local_get(r);
                    b.operand(cx, ins, &args[0]);
                    if wide {
                        ins.i64_ge_u();
                    } else {
                        ins.i32_ge_u();
                    }
                    ins.local_get(r);
                });
            }
            UInt8CheckedSub | UIntCheckedSub | UInt64CheckedSub => {
                let wide = op == UInt64CheckedSub;
                let repr = if wide { Repr::I64 } else { Repr::I32 };
                self.option_of(cx, ins, dst, repr, |b, cx, ins| {
                    b.operand(cx, ins, &args[0]);
                    b.operand(cx, ins, &args[1]);
                    if wide {
                        ins.i64_ge_u();
                    } else {
                        ins.i32_ge_u();
                    }
                    b.operand(cx, ins, &args[0]);
                    b.operand(cx, ins, &args[1]);
                    if wide {
                        ins.i64_sub();
                    } else {
                        ins.i32_sub();
                    }
                });
            }
            UInt8Parse | UIntParse | UInt64Parse => {
                let (max, wide) = match op {
                    UInt8Parse => (0xFF, 0),
                    UIntParse => (u32::MAX as i64, 0),
                    _ => (-1, 1),
                };
                let Some(ty) = dst.map(|d| cx.f.vars[d].ty) else {
                    self.internal(format!("`parse` without a destination in {}", cx.f.name));
                    return;
                };
                let Some((some, none, _)) = self.option_parts(ty) else {
                    self.internal(format!(
                        "`parse` does not return an Option in {}",
                        cx.f.name
                    ));
                    return;
                };
                self.operand(cx, ins, &args[0]);
                ins.i64_const(max);
                ins.i32_const(wide);
                ins.i32_const(some as i32);
                ins.i32_const(none as i32);
                let f = self.rt("uint_parse");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            UInt8ToString => {
                self.operand(cx, ins, &args[0]);
                let f = self.rt("int_to_string");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            UIntToString | UInt64ToString => {
                self.operand(cx, ins, &args[0]);
                if op == UIntToString {
                    ins.i64_extend_i32_u();
                }
                let f = self.rt("uint64_to_string");
                ins.call(f);
                self.assign(cx, ins, dst, Repr::Ref);
            }
            UInt8BitAnd | UIntBitAnd | UInt64BitAnd => self.bit(ins, dst, args, cx, "and"),
            UInt8BitOr | UIntBitOr | UInt64BitOr => self.bit(ins, dst, args, cx, "or"),
            UInt8BitXor | UIntBitXor | UInt64BitXor => self.bit(ins, dst, args, cx, "xor"),
            UInt8BitNot | UIntBitNot => {
                self.operand(cx, ins, &args[0]);
                ins.i32_const(if op == UInt8BitNot { 0xFF } else { -1 });
                ins.i32_xor();
                self.assign(cx, ins, dst, Repr::I32);
            }
            UInt64BitNot => {
                self.operand(cx, ins, &args[0]);
                ins.i64_const(-1);
                ins.i64_xor();
                self.assign(cx, ins, dst, Repr::I64);
            }
            // A UInt8 is below 256: shifted left by 8 or more it has no low bits left, and shifted
            // right as a 32-bit value it fills with 0.
            UInt8ShiftLeft => {
                if let Some(k) = cx.const_i32(&args[1])
                    && k >= 0
                {
                    if k == 0 {
                        self.operand(cx, ins, &args[0]);
                    } else if k < 8 {
                        self.operand(cx, ins, &args[0]);
                        ins.i32_const(k);
                        ins.i32_shl();
                        ins.i32_const(0xFF);
                        ins.i32_and();
                    } else {
                        ins.i32_const(0);
                    }
                    self.assign(cx, ins, dst, Repr::I32);
                } else {
                    self.operand(cx, ins, &args[1]);
                    ins.i32_const(32);
                    ins.i32_lt_u();
                    ins.if_(BlockType::Result(ValType::I32));
                    self.operand(cx, ins, &args[0]);
                    self.operand(cx, ins, &args[1]);
                    ins.i32_shl();
                    ins.else_();
                    self.operand(cx, ins, &args[0]);
                    self.operand(cx, ins, &args[1]);
                    let f = self.rt("ishl");
                    ins.call(f);
                    ins.end();
                    ins.i32_const(0xFF);
                    ins.i32_and();
                    self.assign(cx, ins, dst, Repr::I32);
                }
            }
            UIntShiftLeft => self.shift(cx, ins, dst, args, "ishl"),
            UInt8ShiftRight => {
                if let Some(k) = cx.const_i32(&args[1])
                    && k >= 8
                {
                    ins.i32_const(0);
                    self.assign(cx, ins, dst, Repr::I32);
                } else {
                    self.shift(cx, ins, dst, args, "iushr");
                }
            }
            UIntShiftRight => self.shift(cx, ins, dst, args, "iushr"),
            UInt64ShiftLeft => self.shift64(cx, ins, dst, args, "lshl"),
            UInt64ShiftRight => self.shift64(cx, ins, dst, args, "lushr"),
            FloatFromInt => {
                self.operand(cx, ins, &args[0]);
                ins.f64_convert_i32_s();
                self.assign(cx, ins, dst, Repr::F64);
            }
            FloatSqrt => {
                self.operand(cx, ins, &args[0]);
                ins.f64_sqrt();
                self.assign(cx, ins, dst, Repr::F64);
            }
            CellNew => {
                let Some(d) = dst else { return };
                let content = args
                    .first()
                    .map_or(Repr::Void, |o| Self::operand_repr(cx.f, o));
                let desc = self.desc(DescKey {
                    kind: 0,
                    tag: 0,
                    enum_id: -1,
                    name: "$Cell".to_owned(),
                    show: None,
                    refs: vec![content == Repr::Ref],
                    stride: 0,
                });
                self.alloc(cx, ins, d, desc, 1);
                if let Some(a) = args.first() {
                    self.store_slot(cx, ins, d, 0, a);
                } else {
                    self.store_slot(cx, ins, d, 0, &Operand::Const(Const::Unit));
                }
            }
            CellGet => {
                if let Some(d) = dst {
                    let base = match &args[0] {
                        Operand::Var(v) => *v,
                        _ => {
                            self.internal("cell base is not a variable");
                            return;
                        }
                    };
                    ins.local_get(cx.local(base));
                    match cx.f.vars[d].repr {
                        Repr::I32 | Repr::Ref => {
                            ins.i32_load(mem(HDR, 4));
                        }
                        Repr::I64 => {
                            ins.i64_load(mem(HDR, 8));
                        }
                        Repr::F64 => {
                            ins.f64_load(mem(HDR, 8));
                        }
                        Repr::Void => {}
                    }
                    ins.local_set(cx.local(d));
                    // The reader gets a reference of its own (the C runtime dups in
                    // `em_cell_get`), so the caller may give up what it reads.
                    if cx.f.vars[d].repr == Repr::Ref {
                        Self::dup_local(ins, cx.local(d), cx.scratch(Repr::I32, 0));
                    }
                }
            }
            CellSet => {
                let base = match &args[0] {
                    Operand::Var(v) => *v,
                    _ => {
                        self.internal("cell base is not a variable");
                        return;
                    }
                };
                match Self::operand_repr(cx.f, &args[1]) {
                    Repr::Ref => {
                        // The cell takes the reference to the new value, and gives up the old one.
                        let old = cx.scratch(Repr::Ref, 0);
                        ins.local_get(cx.local(base));
                        ins.i32_load(mem(HDR, 4));
                        ins.local_set(old);
                        self.store_slot(cx, ins, base, 0, &args[1]);
                        ins.local_get(old);
                        let drop = self.rt("drop");
                        ins.call(drop);
                    }
                    Repr::Void => {}
                    _ => self.store_slot(cx, ins, base, 0, &args[1]),
                }
            }
            other => {
                self.internal(format!("builtin {other:?} left in {}", cx.f.name));
            }
        }
    }

    /// Pushes `value` as the 8-byte word that an array holds. `None` is a `()`, whose word is 0.
    fn word(&mut self, cx: &mut FnCtx, ins: &mut InstructionSink, value: Option<&Operand>) {
        let Some(value) = value else {
            ins.i64_const(0);
            return;
        };
        self.operand(cx, ins, value);
        match Self::operand_repr(cx.f, value) {
            Repr::I32 | Repr::Ref => {
                ins.i64_extend_i32_u();
            }
            Repr::I64 => {}
            Repr::F64 => {
                ins.i64_reinterpret_f64();
            }
            Repr::Void => {
                ins.i64_const(0);
            }
        }
    }

    /// Copies the inline array element at `index` of `a` into the locals of the value in `dst`
    /// (E1 step 5, E2 step 3). `slots` is the element stride of the array descriptor, so the
    /// address is `a + HDR + 8 + index * slots * 8`. This is the whole read: no box is allocated
    /// and no reference is duped, because an inline all-scalar element has no references.
    fn load_inline_element(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        a: &Operand,
        index: &Operand,
        dst: VarId,
        slots: usize,
    ) {
        let Some(base) = cx.box_ref else {
            self.internal(format!("no box local in {}", cx.f.name));
            return;
        };
        let leaves = match self.leaves(cx.f.vars[dst].ty) {
            Some(leaves) => leaves.to_vec(),
            None => {
                self.internal(format!("an inline element has no layout in {}", cx.f.name));
                return;
            }
        };
        // The address of the element.
        self.operand(cx, ins, a);
        ins.i32_const((HDR + 8) as i32);
        ins.i32_add();
        self.operand(cx, ins, index);
        ins.i32_const((slots * 8) as i32);
        ins.i32_mul();
        ins.i32_add();
        ins.local_set(base);
        for (k, &r) in leaves.iter().enumerate() {
            ins.local_get(base);
            Self::load_mem(ins, k as u32 * 8, r);
            ins.local_set(cx.leaf(dst, k as u32));
        }
    }

    /// Copies the boxed array element at `index` of `a` into the locals of the value in `dst`
    /// (E1 step 5). The array keeps its own reference to the box.
    fn load_boxed_element(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        a: &Operand,
        index: &Operand,
        dst: VarId,
    ) {
        let Some(box_ref) = cx.box_ref else {
            self.internal(format!("no box local in {}", cx.f.name));
            return;
        };
        self.operand(cx, ins, a);
        self.operand(cx, ins, index);
        ins.i32_const(3);
        ins.i32_shl();
        ins.i32_add();
        ins.i32_load(mem(HDR + 8, 4));
        ins.local_set(box_ref);
        self.unbox_from(cx, ins, dst, box_ref);
    }

    /// `Array.GetOr` with a destination held by value: the element when the index is in range,
    /// otherwise `d`. Both are copies (E1 step 5), so no box is allocated: with inline array
    /// elements the leaves come straight from the array (E2 step 3), and a boxed element is
    /// unboxed. The bounds test is the boxed lowering's unsigned `index < len`.
    fn array_get_or_value(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: VarId,
        args: &[Operand],
    ) {
        let Operand::Var(a) = &args[0] else {
            self.internal(format!("`ArrayGetOr` of a constant in {}", cx.f.name));
            return;
        };
        let array_ty = cx.f.vars[*a].ty;
        let inline = self.inline_array_elem(array_ty);
        // Unsigned, so a negative index is above every length too.
        self.operand(cx, ins, &args[1]);
        self.operand(cx, ins, &args[0]);
        ins.i32_load(mem(HDR, 4));
        ins.i32_lt_u();
        ins.if_(BlockType::Empty);
        match &inline {
            Some(layout) => {
                let slots = layout.slots();
                self.load_inline_element(cx, ins, &args[0], &args[1], dst, slots);
            }
            None => self.load_boxed_element(cx, ins, &args[0], &args[1], dst),
        }
        ins.else_();
        // `d` has the destination's type, so a value held in locals is copied leaf by leaf.
        self.operand(cx, ins, &args[2]);
        self.assign(cx, ins, Some(dst), Repr::Ref);
        ins.end();
    }

    /// `Array.LoadUnchecked` with a destination held by value: copy the element (E1 step 5).
    /// With inline array elements its leaves are loaded straight from the array and no box is
    /// allocated (E2 step 3); the caller has already checked the bounds.
    fn array_load_value(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: VarId,
        args: &[Operand],
    ) {
        let Operand::Var(a) = &args[0] else {
            self.internal(format!(
                "`ArrayLoadUnchecked` of a constant in {}",
                cx.f.name
            ));
            return;
        };
        let array_ty = cx.f.vars[*a].ty;
        match self.inline_array_elem(array_ty) {
            Some(layout) => {
                let slots = layout.slots();
                self.load_inline_element(cx, ins, &args[0], &args[1], dst, slots);
            }
            None => self.load_boxed_element(cx, ins, &args[0], &args[1], dst),
        }
    }

    /// Pushes element `index` of array `a` (an address in a local or on the stack), loaded as
    /// `repr`; a reference is duped, so the value is owned once. `index` must be in range.
    fn array_element(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        a: &Operand,
        index: &Operand,
        repr: Repr,
    ) {
        let off = if let Some(k) = cx.const_i32(index)
            && (0..(1 << 28)).contains(&k)
        {
            self.operand(cx, ins, a);
            HDR + 8 + (k as u32) * 8
        } else {
            self.operand(cx, ins, a);
            self.operand(cx, ins, index);
            ins.i32_const(3);
            ins.i32_shl();
            ins.i32_add();
            HDR + 8
        };
        match repr {
            Repr::I32 => {
                ins.i32_load(mem(off, 4));
            }
            Repr::I64 => {
                ins.i64_load(mem(off, 8));
            }
            Repr::F64 => {
                ins.f64_load(mem(off, 8));
            }
            Repr::Ref => {
                ins.i32_load(mem(off, 4));
                let tmp = cx.scratch(Repr::Ref, 0);
                ins.local_tee(tmp);
                Self::dup_local(ins, tmp, cx.scratch(Repr::I32, 0));
            }
            Repr::Void => unreachable!("no element of the void representation"),
        }
    }

    /// Calls a runtime builtin that returns `Option[A]`: it takes the arguments, then the `Some`
    /// descriptor and the static `None` object.
    fn option_call(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        args: &[Operand],
        name: &'static str,
    ) {
        let Some(ty) = dst.map(|d| cx.f.vars[d].ty) else {
            self.internal(format!("`{name}` without a destination in {}", cx.f.name));
            return;
        };
        let Some((some, none, _)) = self.option_parts(ty) else {
            self.internal(format!(
                "`{name}` does not return an Option in {}",
                cx.f.name
            ));
            return;
        };
        for a in args {
            self.operand(cx, ins, a);
        }
        ins.i32_const(some as i32);
        ins.i32_const(none as i32);
        let f = self.rt(name);
        ins.call(f);
        self.assign(cx, ins, dst, Repr::Ref);
    }

    /// Builds an `Option` of an `i32` or an `i64` (`repr`) in `dst`: `push` leaves on the stack
    /// whether the value is present (an `i32`) and the value.
    fn option_of(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        repr: Repr,
        push: impl FnOnce(&mut Self, &mut FnCtx, &mut InstructionSink),
    ) {
        let Some(ty) = dst.map(|d| cx.f.vars[d].ty) else {
            self.internal(format!("an Option without a destination in {}", cx.f.name));
            return;
        };
        let Some((some, none, _)) = self.option_parts(ty) else {
            self.internal(format!(
                "a builtin does not return an Option in {}",
                cx.f.name
            ));
            return;
        };
        push(self, cx, ins);
        ins.i32_const(some as i32);
        ins.i32_const(none as i32);
        let f = self.rt(if repr == Repr::I64 {
            "opt_i64"
        } else {
            "opt_i32"
        });
        ins.call(f);
        self.assign(cx, ins, dst, Repr::Ref);
    }

    fn bit(
        &mut self,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        args: &[Operand],
        cx: &mut FnCtx,
        which: &str,
    ) {
        self.operand(cx, ins, &args[0]);
        self.operand(cx, ins, &args[1]);
        let r = Self::operand_repr(cx.f, &args[0]);
        match (which, r) {
            ("and", Repr::I64) => {
                ins.i64_and();
            }
            ("or", Repr::I64) => {
                ins.i64_or();
            }
            ("xor", Repr::I64) => {
                ins.i64_xor();
            }
            ("and", _) => {
                ins.i32_and();
            }
            ("or", _) => {
                ins.i32_or();
            }
            _ => {
                ins.i32_xor();
            }
        }
        self.assign(cx, ins, dst, r);
    }

    fn shift(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        args: &[Operand],
        name: &'static str,
    ) {
        if let Some(k) = cx.const_i32(&args[1])
            && k >= 0
        {
            if k == 0 {
                self.operand(cx, ins, &args[0]);
            } else if k < 32 {
                self.operand(cx, ins, &args[0]);
                ins.i32_const(k);
                match name {
                    "ishl" => {
                        ins.i32_shl();
                    }
                    "ishr" => {
                        ins.i32_shr_s();
                    }
                    _ => {
                        ins.i32_shr_u();
                    }
                }
            } else if name == "ishr" {
                self.operand(cx, ins, &args[0]);
                ins.i32_const(31);
                ins.i32_shr_s();
            } else {
                ins.i32_const(0);
            }
            self.assign(cx, ins, dst, Repr::I32);
            return;
        }
        // Fast path for in-range dynamic shifts (`0 <= k < 32` iff `(u32)k < 32`); negative and
        // oversized shifts delegate to the runtime helper so defects and clamping match exactly.
        self.operand(cx, ins, &args[1]);
        ins.i32_const(32);
        ins.i32_lt_u();
        ins.if_(BlockType::Result(ValType::I32));
        self.operand(cx, ins, &args[0]);
        self.operand(cx, ins, &args[1]);
        match name {
            "ishl" => {
                ins.i32_shl();
            }
            "ishr" => {
                ins.i32_shr_s();
            }
            _ => {
                ins.i32_shr_u();
            }
        }
        ins.else_();
        self.operand(cx, ins, &args[0]);
        self.operand(cx, ins, &args[1]);
        let f = self.rt(name);
        ins.call(f);
        ins.end();
        self.assign(cx, ins, dst, Repr::I32);
    }

    fn shift64(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        args: &[Operand],
        name: &'static str,
    ) {
        if let Some(k) = cx.const_i32(&args[1])
            && k >= 0
        {
            if k == 0 {
                self.operand(cx, ins, &args[0]);
            } else if k < 64 {
                self.operand(cx, ins, &args[0]);
                ins.i64_const(k as i64);
                match name {
                    "lshl" => {
                        ins.i64_shl();
                    }
                    "lshr" => {
                        ins.i64_shr_s();
                    }
                    _ => {
                        ins.i64_shr_u();
                    }
                }
            } else if name == "lshr" {
                self.operand(cx, ins, &args[0]);
                ins.i64_const(63);
                ins.i64_shr_s();
            } else {
                ins.i64_const(0);
            }
            self.assign(cx, ins, dst, Repr::I64);
            return;
        }
        self.operand(cx, ins, &args[1]);
        ins.i32_const(64);
        ins.i32_lt_u();
        ins.if_(BlockType::Result(ValType::I64));
        self.operand(cx, ins, &args[0]);
        self.operand(cx, ins, &args[1]);
        ins.i64_extend_i32_u();
        match name {
            "lshl" => {
                ins.i64_shl();
            }
            "lshr" => {
                ins.i64_shr_s();
            }
            _ => {
                ins.i64_shr_u();
            }
        }
        ins.else_();
        self.operand(cx, ins, &args[0]);
        self.operand(cx, ins, &args[1]);
        let f = self.rt(name);
        ins.call(f);
        ins.end();
        self.assign(cx, ins, dst, Repr::I64);
    }
}
