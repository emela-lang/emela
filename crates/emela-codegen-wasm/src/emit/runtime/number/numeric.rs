//! Integer division, shifts and the float remainder.

use super::*;

pub(in crate::emit::runtime) const FUNCS: &[Sig] = &[
    ("idiv", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("irem", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("ineg", &[ValType::I32], &[ValType::I32]),
    ("ishl", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("ishr", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("iushr", &[ValType::I32, ValType::I32], &[ValType::I32]),
    ("ldiv", &[ValType::I64, ValType::I64], &[ValType::I64]),
    ("lrem", &[ValType::I64, ValType::I64], &[ValType::I64]),
    ("lneg", &[ValType::I64], &[ValType::I64]),
    ("lshl", &[ValType::I64, ValType::I32], &[ValType::I64]),
    ("lshr", &[ValType::I64, ValType::I32], &[ValType::I64]),
    ("lushr", &[ValType::I64, ValType::I32], &[ValType::I64]),
    ("fmod", &[ValType::F64, ValType::F64], &[ValType::F64]),
];

pub(in crate::emit::runtime) fn locals(name: &str) -> Vec<(u32, ValType)> {
    match name {
        "ishl" | "ishr" | "iushr" | "lshl" | "lshr" | "lushr" => i32s(2),
        "fmod" => vec![(4, ValType::I64), (2, ValType::I32)], // ax, ay, mx, my, n, k
        _ => Vec::new(),
    }
}

pub(in crate::emit::runtime) fn emit(
    b: &mut Builder,
    name: &str,
    ins: &mut InstructionSink,
) -> bool {
    match name {
        "idiv" | "irem" | "ineg" => int_binop(ins, name),
        "ishl" | "ishr" | "iushr" => ishift(b, ins, name),
        "ldiv" | "lrem" | "lneg" => l_int_binop(ins, name),
        "lshl" | "lshr" | "lushr" => lshift(b, ins, name),
        "fmod" => fmod(ins),
        _ => return false,
    }
    true
}

// ---- numeric helpers ----

fn int_binop(ins: &mut InstructionSink, name: &str) {
    let neg = |ins: &mut InstructionSink| {
        ins.i32_const(0);
        ins.local_get(0);
        ins.i32_sub();
    };
    match name {
        "ineg" => neg(ins),
        "idiv" => {
            ins.local_get(1);
            ins.i32_const(-1);
            ins.i32_eq();
            ins.if_(BlockType::Result(ValType::I32));
            neg(ins);
            ins.else_();
            ins.local_get(0);
            ins.local_get(1);
            ins.i32_div_s();
            ins.end();
        }
        "irem" => {
            ins.local_get(1);
            ins.i32_const(-1);
            ins.i32_eq();
            ins.if_(BlockType::Result(ValType::I32));
            ins.i32_const(0);
            ins.else_();
            ins.local_get(0);
            ins.local_get(1);
            ins.i32_rem_s();
            ins.end();
        }
        _ => {}
    }
}

fn l_int_binop(ins: &mut InstructionSink, name: &str) {
    let neg = |ins: &mut InstructionSink| {
        ins.i64_const(0);
        ins.local_get(0);
        ins.i64_sub();
    };
    match name {
        "lneg" => neg(ins),
        "ldiv" => {
            ins.local_get(1);
            ins.i64_const(-1);
            ins.i64_eq();
            ins.if_(BlockType::Result(ValType::I64));
            neg(ins);
            ins.else_();
            ins.local_get(0);
            ins.local_get(1);
            ins.i64_div_s();
            ins.end();
        }
        "lrem" => {
            ins.local_get(1);
            ins.i64_const(-1);
            ins.i64_eq();
            ins.if_(BlockType::Result(ValType::I64));
            ins.i64_const(0);
            ins.else_();
            ins.local_get(0);
            ins.local_get(1);
            ins.i64_rem_s();
            ins.end();
        }
        _ => {}
    }
}

fn ishift(b: &mut Builder, ins: &mut InstructionSink, name: &str) {
    negative_shift(b, ins, Repr::I32);
    ins.local_get(1);
    ins.i32_const(32);
    ins.i32_ge_u();
    ins.if_(BlockType::Result(ValType::I32));
    match name {
        "ishr" => {
            ins.local_get(0);
            ins.i32_const(31);
            ins.i32_shr_s();
        }
        _ => {
            ins.i32_const(0);
        }
    }
    ins.else_();
    ins.local_get(0);
    ins.local_get(1);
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
    ins.end();
}

fn lshift(b: &mut Builder, ins: &mut InstructionSink, name: &str) {
    negative_shift(b, ins, Repr::I64);
    ins.local_get(1);
    ins.i32_const(64);
    ins.i32_ge_u();
    ins.if_(BlockType::Result(ValType::I64));
    match name {
        "lshr" => {
            ins.local_get(0);
            ins.i64_const(63);
            ins.i64_shr_s();
        }
        _ => {
            ins.i64_const(0);
        }
    }
    ins.else_();
    ins.local_get(0);
    ins.local_get(1);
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
    ins.end();
}

/// Raises `negative shift amount: <by>` when the shift amount is negative, then returns a dummy.
fn negative_shift(b: &mut Builder, ins: &mut InstructionSink, ret: Repr) {
    ins.local_get(1);
    ins.i32_const(0);
    ins.i32_lt_s();
    ins.if_(BlockType::Empty);
    const SHOWN: u32 = 2;
    const MSG: u32 = 3;
    let prefix = b.string_literal(b"negative shift amount: ");
    ins.local_get(1);
    ins.call(rt(b, "int_to_string"));
    ins.local_set(SHOWN);
    ins.i32_const(prefix as i32);
    ins.local_get(SHOWN);
    ins.call(rt(b, "str_append"));
    ins.local_set(MSG);
    // `raise` and `str_append` borrow their arguments.
    ins.local_get(MSG);
    ins.call(rt(b, "raise"));
    for l in [SHOWN, MSG] {
        ins.local_get(l);
        ins.call(rt(b, "drop"));
    }
    dummy_return(ins, ret);
    ins.end();
}

/// The remainder of truncated division, exactly: `x - y * trunc(x / y)` without rounding the
/// quotient or the product, with the sign of `x`.
///
/// Both magnitudes are an integer below 2^53 times a power of two, `mx * 2^ex` and `my * 2^ey`,
/// and `ex >= ey` once `|x| < |y|` is out of the way. The remainder is then
/// `(mx * 2^(ex - ey) mod my) * 2^ey`. Multiplying by the power 11 bits at a time keeps every
/// product in 64 bits, because the remainder so far is below `my`.
fn fmod(ins: &mut InstructionSink) {
    const X: u32 = 0;
    const Y: u32 = 1;
    const AX: u32 = 2;
    const AY: u32 = 3;
    const MX: u32 = 4;
    const MY: u32 = 5;
    const N: u32 = 6;
    const K: u32 = 7;
    const INFINITY: i64 = 0x7FF0_0000_0000_0000;
    const HIDDEN: i64 = 1 << 52;
    const STEP: i32 = 11;

    for (from, to) in [(X, AX), (Y, AY)] {
        ins.local_get(from);
        ins.f64_abs();
        ins.i64_reinterpret_f64();
        ins.local_set(to);
    }
    // NaN for a zero divisor, an infinite dividend and a NaN operand.
    ins.local_get(AY);
    ins.i64_eqz();
    ins.local_get(AX);
    ins.i64_const(INFINITY);
    ins.i64_ge_u();
    ins.i32_or();
    ins.local_get(AY);
    ins.i64_const(INFINITY);
    ins.i64_gt_u();
    ins.i32_or();
    ins.if_(BlockType::Empty);
    ins.f64_const(f64::NAN.into());
    ins.return_();
    ins.end();
    // Magnitudes are ordered as their bits are. This also takes every infinite divisor.
    ins.local_get(AX);
    ins.local_get(AY);
    ins.i64_lt_u();
    ins.if_(BlockType::Empty);
    ins.local_get(X);
    ins.return_();
    ins.end();
    // The exponent field of a subnormal is 0 and stands for the exponent of field 1.
    let exponent = |ins: &mut InstructionSink, bits: u32| {
        ins.local_get(bits);
        ins.i64_const(52);
        ins.i64_shr_u();
        ins.i32_wrap_i64();
        ins.local_get(bits);
        ins.i64_const(HIDDEN);
        ins.i64_lt_u();
        ins.i32_add();
    };
    exponent(ins, AX);
    exponent(ins, AY);
    ins.i32_sub();
    ins.local_set(N);
    for (bits, mantissa) in [(AX, MX), (AY, MY)] {
        ins.local_get(bits);
        ins.i64_const(HIDDEN - 1);
        ins.i64_and();
        ins.i64_const(HIDDEN);
        ins.i64_const(0);
        ins.local_get(bits);
        ins.i64_const(HIDDEN);
        ins.i64_ge_u();
        ins.select();
        ins.i64_or();
        ins.local_set(mantissa);
    }
    ins.local_get(MX);
    ins.local_get(MY);
    ins.i64_rem_u();
    ins.local_set(MX);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(N);
    ins.i32_eqz();
    ins.local_get(MX);
    ins.i64_eqz();
    ins.i32_or();
    ins.br_if(1);
    ins.local_get(N);
    ins.i32_const(STEP);
    ins.local_get(N);
    ins.i32_const(STEP);
    ins.i32_lt_s();
    ins.select();
    ins.local_set(K);
    ins.local_get(MX);
    ins.local_get(K);
    ins.i64_extend_i32_u();
    ins.i64_shl();
    ins.local_get(MY);
    ins.i64_rem_u();
    ins.local_set(MX);
    ins.local_get(N);
    ins.local_get(K);
    ins.i32_sub();
    ins.local_set(N);
    ins.br(0);
    ins.end();
    ins.end();
    // `|y| / my` is the power of two of `y`, and the result is a multiple of it below `|y|`, so
    // neither operation rounds.
    ins.local_get(MX);
    ins.f64_convert_i64_u();
    ins.local_get(AY);
    ins.f64_reinterpret_i64();
    ins.local_get(MY);
    ins.f64_convert_i64_u();
    ins.f64_div();
    ins.f64_mul();
    ins.local_get(X);
    ins.f64_copysign();
}
