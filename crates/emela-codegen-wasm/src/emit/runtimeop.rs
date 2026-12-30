//! Lowering of the `RuntimeOp` operations.

use super::*;

use emela_lir::RuntimeOp;

impl<'m> Builder<'m> {
    pub(super) fn runtime_op(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        op: RuntimeOp,
        args: &[Operand],
    ) {
        match op {
            RuntimeOp::Concat => return self.concat(cx, ins, dst, args),
            RuntimeOp::ArrayOwn => return self.array_own(cx, ins, dst, args),
            RuntimeOp::ArrayNew => return self.array_new(cx, ins, dst, args),
            _ => {}
        }
        let name = match op {
            RuntimeOp::ShowString => "show_string",
            RuntimeOp::Concat | RuntimeOp::ArrayOwn | RuntimeOp::ArrayNew => {
                unreachable!("emitted above")
            }
            RuntimeOp::DebugPrint => "debug_print",
            RuntimeOp::Defect => "raise",
            RuntimeOp::DefectAt => "raise_at",
            RuntimeOp::DefectTake => "defect_take",
            RuntimeOp::DefectResume => "throw",
            RuntimeOp::Point => "point",
            RuntimeOp::Hold => "hold",
            RuntimeOp::Unhold => "unhold",
            RuntimeOp::Released => "released",
            RuntimeOp::ReleaseFailed => "release_failed",
            RuntimeOp::ReleaseRaised => {
                ins.i32_const(0);
                "release_failed"
            }
            RuntimeOp::Release => unreachable!("releases end before the Heap IR"),
        };
        for a in args {
            self.operand(cx, ins, a);
        }
        let f = self.rt(name);
        ins.call(f);
        let ret = match op {
            RuntimeOp::ShowString | RuntimeOp::DefectTake => Repr::Ref,
            _ => Repr::Void,
        };
        self.assign(cx, ins, dst, ret);
    }

    /// `array_own(a)`: `a` itself when its count is 1, and otherwise a copy of it, with the
    /// reference to `a` released. Static data has a count of 0, so it is copied.
    fn array_own(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        args: &[Operand],
    ) {
        let (Some(dst), [array]) = (dst, args) else {
            self.internal(format!(
                "`array_own` without a destination in {}",
                cx.f.name
            ));
            return;
        };
        self.operand(cx, ins, array);
        ins.i32_load(mem(0, 4));
        ins.i32_const(1);
        ins.i32_eq();
        ins.if_(BlockType::Result(ValType::I32));
        self.operand(cx, ins, array);
        ins.else_();
        self.operand(cx, ins, array);
        ins.i32_const(0);
        self.operand(cx, ins, array);
        ins.i32_load(mem(HDR, 4));
        let copy = self.rt("array_copy");
        ins.call(copy);
        self.operand(cx, ins, array);
        let drop = self.rt("drop");
        ins.call(drop);
        ins.end();
        ins.local_set(cx.local(dst));
    }

    /// `array_new(lo, hi)`: an array of `max(0, hi - lo)` elements, counted in 64 bits because the
    /// difference of two `i32`s may not fit one.
    fn array_new(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        args: &[Operand],
    ) {
        let (Some(dst), [lo, hi]) = (dst, args) else {
            self.internal(format!(
                "`array_new` without a destination in {}",
                cx.f.name
            ));
            return;
        };
        self.operand(cx, ins, hi);
        self.operand(cx, ins, lo);
        ins.i32_gt_s();
        ins.if_(BlockType::Result(ValType::I64));
        self.operand(cx, ins, hi);
        ins.i64_extend_i32_s();
        self.operand(cx, ins, lo);
        ins.i64_extend_i32_s();
        ins.i64_sub();
        ins.else_();
        ins.i64_const(0);
        ins.end();
        let desc = self.array_desc(cx.f.vars[dst].ty);
        ins.i32_const(desc as i32);
        let new = self.rt("array_new");
        ins.call(new);
        ins.local_set(cx.local(dst));
    }

    /// Pushes the sum of the byte lengths of `parts` as an i64.
    pub(super) fn total_length(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        parts: &[Operand],
    ) {
        for (i, part) in parts.iter().enumerate() {
            self.operand(cx, ins, part);
            ins.i32_load(mem(HDR, 4));
            ins.i64_extend_i32_u();
            if i > 0 {
                ins.i64_add();
            }
        }
    }

    /// `concat(parts…)`: the byte lengths are read once to make one String, then each part is
    /// copied into it. The destination local holds the new String while the parts are copied;
    /// the offset of each part is the sum of the lengths before it, which is read again there
    /// (a few loads, and the alternative would be another local).
    ///
    /// The total is summed in i64: the parts can add up past 2^32, and `str_new` refuses a length
    /// no wasm32 string can hold (issue #859). The offsets are i32 because the checked total fits
    /// one.
    fn concat(
        &mut self,
        cx: &mut FnCtx,
        ins: &mut InstructionSink,
        dst: Option<VarId>,
        args: &[Operand],
    ) {
        // A pure value whose result is unused allocates nothing.
        let Some(dst) = dst else { return };
        debug_assert!(args.len() > 1, "a concat of fewer than two parts");
        self.total_length(cx, ins, args);
        let new = self.rt("str_new");
        ins.call(new);
        ins.local_set(cx.local(dst));
        let copy = self.rt("copy_range");
        for (i, a) in args.iter().enumerate() {
            // `(dst, dst offset, src, src offset, length)`; the offsets are in bytes from the
            // start of the string, and `copy_range` skips the header of each side.
            ins.local_get(cx.local(dst));
            if i == 0 {
                ins.i32_const(0);
            }
            for (j, b) in args.iter().take(i).enumerate() {
                self.operand(cx, ins, b);
                ins.i32_load(mem(HDR, 4));
                if j > 0 {
                    ins.i32_add();
                }
            }
            self.operand(cx, ins, a);
            ins.i32_const(0);
            self.operand(cx, ins, a);
            ins.i32_load(mem(HDR, 4));
            ins.call(copy);
        }
    }
}
