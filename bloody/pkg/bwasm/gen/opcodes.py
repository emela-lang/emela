#!/usr/bin/env python3
"""The opcode table of the package and the code generated from it.

Writes ../instruction.blood, ../sink.blood, ../decode.blood and ../check_tables.blood, and the
body of the `instructions` fixture for both encoders: fixtures/src/all_instructions.rs (Rust,
wasm-encoder) and all_instructions.blood.txt (pasted into ../encoder_tests.blood). Run it from
any directory: python3 gen/opcodes.py
"""
import os
HERE = os.path.dirname(os.path.abspath(__file__)) + "/"
OUT = HERE + "../"
# Instruction table: (Variant, method, wat name, opcode, prefix(None|0xFC), imm kind, signature)
# imm kinds: none, bt, label, labels, func, callind, local, global, table, memarg, mem, i32, i64, f32, f64,
#            tys, heap, memcopy, meminit, data, tableinit, elem, tablecopy
# signature for simple numeric ops: "params->results" with letters i I f F (i32 i64 f32 f64)
T = []
def add(v, m, w, op, imm="none", sig=None, pre=None):
    T.append(dict(v=v, m=m, w=w, op=op, imm=imm, sig=sig, pre=pre))

add("Unreachable","unreachable","unreachable",0x00)
add("Nop","nop","nop",0x01)
add("Block","block","block",0x02,"bt")
add("Loop","loop_","loop",0x03,"bt")
add("If","if_","if",0x04,"bt")
add("Else","else_","else",0x05)
add("End","end","end",0x0B)
add("Br","br","br",0x0C,"label")
add("BrIf","br_if","br_if",0x0D,"label")
add("BrTable","br_table","br_table",0x0E,"labels")
add("Return","return_","return",0x0F)
add("Call","call","call",0x10,"func")
add("CallIndirect","call_indirect","call_indirect",0x11,"callind")
add("ReturnCall","return_call","return_call",0x12,"func")
add("ReturnCallIndirect","return_call_indirect","return_call_indirect",0x13,"callind")
add("Drop","drop","drop",0x1A)
add("Select","select","select",0x1B)
add("TypedSelect","typed_select_multi","select",0x1C,"tys")
add("LocalGet","local_get","local.get",0x20,"local")
add("LocalSet","local_set","local.set",0x21,"local")
add("LocalTee","local_tee","local.tee",0x22,"local")
add("GlobalGet","global_get","global.get",0x23,"global")
add("GlobalSet","global_set","global.set",0x24,"global")
add("TableGet","table_get","table.get",0x25,"table")
add("TableSet","table_set","table.set",0x26,"table")
loads = [("I32Load","i32_load","i32.load",0x28,"i",2),("I64Load","i64_load","i64.load",0x29,"I",3),("F32Load","f32_load","f32.load",0x2A,"f",2),("F64Load","f64_load","f64.load",0x2B,"F",3),
 ("I32Load8S","i32_load8_s","i32.load8_s",0x2C,"i",0),("I32Load8U","i32_load8_u","i32.load8_u",0x2D,"i",0),("I32Load16S","i32_load16_s","i32.load16_s",0x2E,"i",1),("I32Load16U","i32_load16_u","i32.load16_u",0x2F,"i",1),
 ("I64Load8S","i64_load8_s","i64.load8_s",0x30,"I",0),("I64Load8U","i64_load8_u","i64.load8_u",0x31,"I",0),("I64Load16S","i64_load16_s","i64.load16_s",0x32,"I",1),("I64Load16U","i64_load16_u","i64.load16_u",0x33,"I",1),("I64Load32S","i64_load32_s","i64.load32_s",0x34,"I",2),("I64Load32U","i64_load32_u","i64.load32_u",0x35,"I",2)]
for v,m,w,op,t,a in loads: add(v,m,w,op,"memarg",("load",t,a))
stores = [("I32Store","i32_store","i32.store",0x36,"i",2),("I64Store","i64_store","i64.store",0x37,"I",3),("F32Store","f32_store","f32.store",0x38,"f",2),("F64Store","f64_store","f64.store",0x39,"F",3),
 ("I32Store8","i32_store8","i32.store8",0x3A,"i",0),("I32Store16","i32_store16","i32.store16",0x3B,"i",1),("I64Store8","i64_store8","i64.store8",0x3C,"I",0),("I64Store16","i64_store16","i64.store16",0x3D,"I",1),("I64Store32","i64_store32","i64.store32",0x3E,"I",2)]
for v,m,w,op,t,a in stores: add(v,m,w,op,"memarg",("store",t,a))
add("MemorySize","memory_size","memory.size",0x3F,"mem")
add("MemoryGrow","memory_grow","memory.grow",0x40,"mem")
add("I32Const","i32_const","i32.const",0x41,"i32")
add("I64Const","i64_const","i64.const",0x42,"i64")
add("F32Const","f32_const","f32.const",0x43,"f32")
add("F64Const","f64_const","f64.const",0x44,"f64")
def cmp(prefix, P, start, names, sig):
    for i,n in enumerate(names):
        V = P + "".join(x.capitalize() if x not in ("s","u") else x.upper() for x in n.split("_"))
        add(V, prefix.lower()+"_"+n, prefix.lower()+"."+n, start+i, "none", sig)
add("I32Eqz","i32_eqz","i32.eqz",0x45,"none","i->i")
cmp("I32","I32",0x46,["eq","ne","lt_s","lt_u","gt_s","gt_u","le_s","le_u","ge_s","ge_u"],"ii->i")
add("I64Eqz","i64_eqz","i64.eqz",0x50,"none","I->i")
cmp("I64","I64",0x51,["eq","ne","lt_s","lt_u","gt_s","gt_u","le_s","le_u","ge_s","ge_u"],"II->i")
cmp("F32","F32",0x5B,["eq","ne","lt","gt","le","ge"],"ff->i")
cmp("F64","F64",0x61,["eq","ne","lt","gt","le","ge"],"FF->i")
cmp("I32","I32",0x67,["clz","ctz","popcnt"],"i->i")
cmp("I32","I32",0x6A,["add","sub","mul","div_s","div_u","rem_s","rem_u","and","or","xor","shl","shr_s","shr_u","rotl","rotr"],"ii->i")
cmp("I64","I64",0x79,["clz","ctz","popcnt"],"I->I")
cmp("I64","I64",0x7C,["add","sub","mul","div_s","div_u","rem_s","rem_u","and","or","xor","shl","shr_s","shr_u","rotl","rotr"],"II->I")
cmp("F32","F32",0x8B,["abs","neg","ceil","floor","trunc","nearest","sqrt"],"f->f")
cmp("F32","F32",0x92,["add","sub","mul","div","min","max","copysign"],"ff->f")
cmp("F64","F64",0x99,["abs","neg","ceil","floor","trunc","nearest","sqrt"],"F->F")
cmp("F64","F64",0xA0,["add","sub","mul","div","min","max","copysign"],"FF->F")
conv = [("I32WrapI64","i32_wrap_i64","i32.wrap_i64","I->i"),
 ("I32TruncF32S","i32_trunc_f32_s","i32.trunc_f32_s","f->i"),("I32TruncF32U","i32_trunc_f32_u","i32.trunc_f32_u","f->i"),("I32TruncF64S","i32_trunc_f64_s","i32.trunc_f64_s","F->i"),("I32TruncF64U","i32_trunc_f64_u","i32.trunc_f64_u","F->i"),
 ("I64ExtendI32S","i64_extend_i32_s","i64.extend_i32_s","i->I"),("I64ExtendI32U","i64_extend_i32_u","i64.extend_i32_u","i->I"),
 ("I64TruncF32S","i64_trunc_f32_s","i64.trunc_f32_s","f->I"),("I64TruncF32U","i64_trunc_f32_u","i64.trunc_f32_u","f->I"),("I64TruncF64S","i64_trunc_f64_s","i64.trunc_f64_s","F->I"),("I64TruncF64U","i64_trunc_f64_u","i64.trunc_f64_u","F->I"),
 ("F32ConvertI32S","f32_convert_i32_s","f32.convert_i32_s","i->f"),("F32ConvertI32U","f32_convert_i32_u","f32.convert_i32_u","i->f"),("F32ConvertI64S","f32_convert_i64_s","f32.convert_i64_s","I->f"),("F32ConvertI64U","f32_convert_i64_u","f32.convert_i64_u","I->f"),
 ("F32DemoteF64","f32_demote_f64","f32.demote_f64","F->f"),
 ("F64ConvertI32S","f64_convert_i32_s","f64.convert_i32_s","i->F"),("F64ConvertI32U","f64_convert_i32_u","f64.convert_i32_u","i->F"),("F64ConvertI64S","f64_convert_i64_s","f64.convert_i64_s","I->F"),("F64ConvertI64U","f64_convert_i64_u","f64.convert_i64_u","I->F"),
 ("F64PromoteF32","f64_promote_f32","f64.promote_f32","f->F"),
 ("I32ReinterpretF32","i32_reinterpret_f32","i32.reinterpret_f32","f->i"),("I64ReinterpretF64","i64_reinterpret_f64","i64.reinterpret_f64","F->I"),("F32ReinterpretI32","f32_reinterpret_i32","f32.reinterpret_i32","i->f"),("F64ReinterpretI64","f64_reinterpret_i64","f64.reinterpret_i64","I->F"),
 ("I32Extend8S","i32_extend8_s","i32.extend8_s","i->i"),("I32Extend16S","i32_extend16_s","i32.extend16_s","i->i"),("I64Extend8S","i64_extend8_s","i64.extend8_s","I->I"),("I64Extend16S","i64_extend16_s","i64.extend16_s","I->I"),("I64Extend32S","i64_extend32_s","i64.extend32_s","I->I")]
for i,(v,m,w,s) in enumerate(conv): add(v,m,w,0xA7+i,"none",s)
add("RefNull","ref_null","ref.null",0xD0,"heap")
add("RefIsNull","ref_is_null","ref.is_null",0xD1)
add("RefFunc","ref_func","ref.func",0xD2,"func")
sat = [("I32TruncSatF32S","i32_trunc_sat_f32_s","i32.trunc_sat_f32_s","f->i"),("I32TruncSatF32U","i32_trunc_sat_f32_u","i32.trunc_sat_f32_u","f->i"),("I32TruncSatF64S","i32_trunc_sat_f64_s","i32.trunc_sat_f64_s","F->i"),("I32TruncSatF64U","i32_trunc_sat_f64_u","i32.trunc_sat_f64_u","F->i"),
 ("I64TruncSatF32S","i64_trunc_sat_f32_s","i64.trunc_sat_f32_s","f->I"),("I64TruncSatF32U","i64_trunc_sat_f32_u","i64.trunc_sat_f32_u","f->I"),("I64TruncSatF64S","i64_trunc_sat_f64_s","i64.trunc_sat_f64_s","F->I"),("I64TruncSatF64U","i64_trunc_sat_f64_u","i64.trunc_sat_f64_u","F->I")]
for i,(v,m,w,s) in enumerate(sat): add(v,m,w,i,"none",s,0xFC)
add("MemoryInit","memory_init","memory.init",8,"meminit",None,0xFC)
add("DataDrop","data_drop","data.drop",9,"data",None,0xFC)
add("MemoryCopy","memory_copy","memory.copy",10,"memcopy",None,0xFC)
add("MemoryFill","memory_fill","memory.fill",11,"mem",None,0xFC)
add("TableInit","table_init","table.init",12,"tableinit",None,0xFC)
add("ElemDrop","elem_drop","elem.drop",13,"elem",None,0xFC)
add("TableCopy","table_copy","table.copy",14,"tablecopy",None,0xFC)
add("TableGrow","table_grow","table.grow",15,"table",None,0xFC)
add("TableSize","table_size","table.size",16,"table",None,0xFC)
add("TableFill","table_fill","table.fill",17,"table",None,0xFC)

TY = {"i":"I32","I":"I64","f":"F32","F":"F64"}
def payload(t):
    k = t['imm']
    return {
        "none": "", "bt": "(BlockType)", "label": "(u32)", "labels": "(Vec<u32>, u32)", "func": "(u32)",
        "callind": " { type_index: u32, table_index: u32 }", "local": "(u32)", "global": "(u32)", "table": "(u32)",
        "memarg": "(MemArg)", "mem": "(u32)", "i32": "(i32)", "i64": "(i64)", "f32": "(u32)", "f64": "(u64)",
        "tys": "(Vec<ValType>)", "heap": "(HeapType)", "memcopy": " { src_mem: u32, dst_mem: u32 }",
        "meminit": " { mem: u32, data_index: u32 }", "data": "(u32)", "tableinit": " { elem_index: u32, table: u32 }",
        "elem": "(u32)", "tablecopy": " { src_table: u32, dst_table: u32 }",
    }[k]
DOC = {"label":"a label depth","func":"a function index","local":"a local index","global":"a global index","table":"a table index","mem":"a memory index","data":"a data segment index","elem":"an element segment index"}
out = []
out.append("""namespace wasm

/// One instruction of the code section, with its immediates.
///
/// The variants and their order follow the opcode table of the core specification for the
/// features this package covers: the MVP, sign extension, non-trapping float-to-int conversion,
/// multi-value, bulk memory, reference types, multi-memory and tail calls. `F32Const` and
/// `F64Const` hold the IEEE 754 bit pattern so that every NaN payload survives a round trip.
/// `TypedSelect` is `select` with an explicit result type list (opcode `0x1c`).
@derive(Eq)
pub enum Instruction {""")
for t in T:
    out.append(f"    {t['v']}{payload(t)}")
out.append("}\n")

# encode: Instruction -> Sink method calls
def call(t, binds):
    k = t['imm']; m = t['m']
    if k == "none": return f"s.{m}()"
    if k in ("bt","label","func","local","global","table","memarg","mem","i32","i64","data","elem","heap"):
        return f"s.{m}({binds[0]})"
    if k == "f32": return f"s.f32_const_bits({binds[0]})"
    if k == "f64": return f"s.f64_const_bits({binds[0]})"
    if k == "labels": return f"s.br_table({binds[0]}, {binds[1]})"
    if k == "callind": return f"s.{m}(table_index, type_index)"
    if k == "tys": return f"s.typed_select_multi({binds[0]})"
    if k == "memcopy": return "s.memory_copy(dst_mem, src_mem)"
    if k == "meminit": return "s.memory_init(mem, data_index)"
    if k == "tableinit": return "s.table_init(table, elem_index)"
    if k == "tablecopy": return "s.table_copy(dst_table, src_table)"
def pat(t):
    k = t['imm']
    if k == "none": return f".{t['v']}"
    if k == "labels": return f".{t['v']}(ls, l)"
    if k == "callind": return f".{t['v']} {{ type_index, table_index }}"
    if k == "memcopy": return f".{t['v']} {{ src_mem, dst_mem }}"
    if k == "meminit": return f".{t['v']} {{ mem, data_index }}"
    if k == "tableinit": return f".{t['v']} {{ elem_index, table }}"
    if k == "tablecopy": return f".{t['v']} {{ src_table, dst_table }}"
    return f".{t['v']}(x)"
out.append("""/// Appends the encoding of `ins` to `s`, byte for byte what the matching [[bwasm.Sink]] method
/// writes.
pub fn Sink.instruction(mut s: Sink, ins: Instruction) {
    match ins {""")
for t in T:
    k = t['imm']
    binds = ["ls","l"] if k == "labels" else ["x"]
    out.append(f"        {pat(t)} => {call(t, binds)},")
out.append("    }\n}\n")
out.append("""/// The instruction's mnemonic in the text format (`i32.add`, `br_table`, `select`).
pub fn Instruction.name(ins: Instruction) -> str {
    match ins {""")
for t in T:
    p = pat(t)
    k = t['imm']
    if k in ("labels",): p = f".{t['v']}(_, _)"
    elif k in ("callind","memcopy","meminit","tableinit","tablecopy"): p = f".{t['v']} {{ .. }}"
    elif k != "none": p = f".{t['v']}(_)"
    out.append(f"        {p} => \"{t['w']}\",")
out.append("    }\n}\n")
open(OUT + "instruction.blood","w").write("\n".join(out))

# sink methods
S = []
S.append("""namespace wasm

/// A byte buffer that instructions are appended to, in their binary encoding.
///
/// Every method appends one instruction exactly as `wasm-encoder`'s `InstructionSink` does:
/// the opcode, then each immediate as an LEB128 number of minimal length. A [[bwasm.Function]]
/// keeps its body in a sink, and a sink of its own is useful to assemble a piece of code
/// before splicing it into a body with [[bwasm.Function.raw]].
pub struct Sink {
    pub bytes: std.bytes.Bytes
}

/// An empty sink.
pub fn Sink.new() -> Sink {
    Sink { bytes: std.bytes.Bytes.new() }
}

/// The number of bytes written so far.
pub fn Sink.len(s: Sink) -> u64 {
    s.bytes.len()
}

/// The bytes written so far.
pub fn Sink.view_of(s: Sink) -> [u8] {
    s.bytes.view_of()
}

/// Appends already-encoded bytes verbatim.
pub fn Sink.raw(mut s: Sink, bytes: [u8]) {
    s.bytes.push_bytes(bytes)
}

/// Consumes the sink and returns its bytes.
pub fn Sink.finish(move s: Sink) -> Vec<u8> {
    match s {
        Sink { bytes } => bytes.into_vec(),
    }
}

/// Appends `select` with one explicit result type (opcode `0x1c`).
pub fn Sink.typed_select(mut s: Sink, ty: ValType) {
    s.bytes.push_byte(0x1c)
    leb.push_u32(mut s.bytes, 1)
    ty.encode(mut s.bytes)
}

/// Appends `f32.const` with the bit pattern of `x`.
pub fn Sink.f32_const(mut s: Sink, x: f32) {
    s.f32_const_bits(std.f32.to_bits(x))
}

/// Appends `f64.const` with the bit pattern of `x`.
pub fn Sink.f64_const(mut s: Sink, x: f64) {
    s.f64_const_bits(std.f64.to_bits(x))
}
""")
def op(t):
    if t['pre'] is None:
        return [f"    s.bytes.push_byte(0x{t['op']:02x})"]
    return [f"    s.bytes.push_byte(0x{t['pre']:02x})", f"    leb.push_u32(mut s.bytes, {t['op']})"]
for t in T:
    k = t['imm']; m = t['m']; w = t['w']
    if k == "none":
        sig = f"pub fn Sink.{m}(mut s: Sink)"; body = op(t); doc = f"/// Appends `{w}`."
    elif k == "bt":
        sig = f"pub fn Sink.{m}(mut s: Sink, ty: BlockType)"; body = op(t) + ["    ty.encode(mut s.bytes)"]; doc = f"/// Appends `{w}` with block type `ty`."
    elif k in DOC:
        name = {"label":"depth","func":"function","local":"local","global":"global","table":"table","mem":"memory","data":"segment","elem":"segment"}[k]
        sig = f"pub fn Sink.{m}(mut s: Sink, {name}: u32)"; body = op(t) + [f"    leb.push_u32(mut s.bytes, {name})"]; doc = f"/// Appends `{w}` with {DOC[k]}."
    elif k == "labels":
        sig = f"pub fn Sink.{m}(mut s: Sink, targets: [u32], default: u32)"
        body = op(t) + ["    leb.push_u32(mut s.bytes, targets.len().to_u32())", "    for t in targets {", "        leb.push_u32(mut s.bytes, t)", "    }", "    leb.push_u32(mut s.bytes, default)"]
        doc = f"/// Appends `{w}` with the label depths `targets` and the depth `default`."
    elif k == "callind":
        sig = f"pub fn Sink.{m}(mut s: Sink, table_index: u32, type_index: u32)"
        body = op(t) + ["    leb.push_u32(mut s.bytes, type_index)", "    leb.push_u32(mut s.bytes, table_index)"]
        doc = f"/// Appends `{w}` through table `table_index` with the signature `type_index`. The\n/// parameters are in `wasm-encoder`'s order; the encoding puts the type index first."
    elif k == "memarg":
        sig = f"pub fn Sink.{m}(mut s: Sink, memarg: MemArg)"; body = op(t) + ["    memarg.encode(mut s.bytes)"]; doc = f"/// Appends `{w}`."
    elif k == "i32":
        sig = f"pub fn Sink.{m}(mut s: Sink, x: i32)"; body = op(t) + ["    leb.push_i32(mut s.bytes, x)"]; doc = f"/// Appends `{w}`."
    elif k == "i64":
        sig = f"pub fn Sink.{m}(mut s: Sink, x: i64)"; body = op(t) + ["    leb.push_i64(mut s.bytes, x)"]; doc = f"/// Appends `{w}`."
    elif k == "f32":
        sig = f"pub fn Sink.f32_const_bits(mut s: Sink, bits: u32)"; body = op(t) + ["    s.bytes.push_u32_le(bits)"]; doc = f"/// Appends `{w}` with the IEEE 754 bit pattern `bits`."
    elif k == "f64":
        sig = f"pub fn Sink.f64_const_bits(mut s: Sink, bits: u64)"; body = op(t) + ["    s.bytes.push_u64_le(bits)"]; doc = f"/// Appends `{w}` with the IEEE 754 bit pattern `bits`."
    elif k == "tys":
        sig = f"pub fn Sink.{m}(mut s: Sink, tys: [ValType])"; body = op(t) + ["    leb.push_u32(mut s.bytes, tys.len().to_u32())", "    for ty in tys {", "        ty.encode(mut s.bytes)", "    }"]; doc = f"/// Appends `select` with the explicit result types `tys` (opcode `0x1c`)."
    elif k == "heap":
        sig = f"pub fn Sink.{m}(mut s: Sink, ty: HeapType)"; body = op(t) + ["    ty.encode(mut s.bytes)"]; doc = f"/// Appends `{w}` of heap type `ty`."
    elif k == "memcopy":
        sig = f"pub fn Sink.{m}(mut s: Sink, dst_mem: u32, src_mem: u32)"; body = op(t) + ["    leb.push_u32(mut s.bytes, dst_mem)", "    leb.push_u32(mut s.bytes, src_mem)"]; doc = f"/// Appends `{w}` from memory `src_mem` to memory `dst_mem`."
    elif k == "meminit":
        sig = f"pub fn Sink.{m}(mut s: Sink, mem: u32, data_index: u32)"; body = op(t) + ["    leb.push_u32(mut s.bytes, data_index)", "    leb.push_u32(mut s.bytes, mem)"]; doc = f"/// Appends `{w}` of memory `mem` from data segment `data_index`."
    elif k == "tableinit":
        sig = f"pub fn Sink.{m}(mut s: Sink, table: u32, elem_index: u32)"; body = op(t) + ["    leb.push_u32(mut s.bytes, elem_index)", "    leb.push_u32(mut s.bytes, table)"]; doc = f"/// Appends `{w}` of table `table` from element segment `elem_index`."
    elif k == "tablecopy":
        sig = f"pub fn Sink.{m}(mut s: Sink, dst_table: u32, src_table: u32)"; body = op(t) + ["    leb.push_u32(mut s.bytes, dst_table)", "    leb.push_u32(mut s.bytes, src_table)"]; doc = f"/// Appends `{w}` from table `src_table` to table `dst_table`."
    else:
        raise Exception(k)
    S.append(doc); S.append(sig + " {"); S.extend(body); S.append("}\n")
open(OUT + "sink.blood","w").write("\n".join(S))

def ctor(t):
    k = t['imm']; v = t['v']
    if k == "none": return f".{v}"
    if k == "bt": return f".{v}(block_type(data, mut c)?)"
    if k in ("label","func","local","global","table","mem","data","elem"): return f".{v}(var_u32(data, mut c)?)"
    if k == "labels": return None
    if k == "callind": return None
    if k == "memarg": return f".{v}(mem_arg(data, mut c)?)"
    if k == "i32": return f".{v}(var_i32(data, mut c)?)"
    if k == "i64": return f".{v}(var_i64(data, mut c)?)"
    if k == "f32": return f".{v}(fixed_u32(data, mut c)?)"
    if k == "f64": return f".{v}(fixed_u64(data, mut c)?)"
    if k == "tys": return None
    if k == "heap": return f".{v}(heap_type(data, mut c)?)"
    return None
special = {
 "BrTable": """{
            let n = size(data, mut c, MAX_BR_TABLE_SIZE, "br_table")?
            let targets: Vec<u32> = []
            for _ in 0..n {
                targets.push(var_u32(data, mut c)?)
            }
            .BrTable(targets, var_u32(data, mut c)?)
        }""",
 "CallIndirect": """{
            let type_index = var_u32(data, mut c)?
            .CallIndirect { type_index, table_index: var_u32(data, mut c)? }
        }""",
 "ReturnCallIndirect": """{
            let type_index = var_u32(data, mut c)?
            .ReturnCallIndirect { type_index, table_index: var_u32(data, mut c)? }
        }""",
 "TypedSelect": """{
            let n = size(data, mut c, MAX_SELECT_TYPES, "select types")?
            let tys: Vec<ValType> = []
            for _ in 0..n {
                tys.push(val_type(data, mut c)?)
            }
            .TypedSelect(tys)
        }""",
 "MemoryInit": """{
            let data_index = var_u32(data, mut c)?
            .MemoryInit { mem: var_u32(data, mut c)?, data_index }
        }""",
 "MemoryCopy": """{
            let dst_mem = var_u32(data, mut c)?
            .MemoryCopy { src_mem: var_u32(data, mut c)?, dst_mem }
        }""",
 "TableInit": """{
            let elem_index = var_u32(data, mut c)?
            .TableInit { elem_index, table: var_u32(data, mut c)? }
        }""",
 "TableCopy": """{
            let dst_table = var_u32(data, mut c)?
            .TableCopy { src_table: var_u32(data, mut c)?, dst_table }
        }""",
}
out = []
out.append("""/// Reads one instruction at `c`. The opcode is consumed first; an unknown opcode is reported at
/// its own offset.
pub fn instruction(data: [u8], mut c: Cursor) -> Instruction fails { bwasm.Error } {
    let at = c.pos
    let op = byte(data, mut c)?
    match op {""")
for t in T:
    if t['pre'] is not None: continue
    body = special.get(t['v']) or ctor(t)
    out.append(f"        0x{t['op']:02x} => {body},")
out.append("""        0xfc => {
            let sub = var_u32(data, mut c)?
            match sub {""")
for t in T:
    if t['pre'] is None: continue
    body = special.get(t['v']) or ctor(t)
    body = body.replace("\n        ", "\n                ")
    out.append(f"                {t['op']} => {body},")
out.append("""                _ => fail bwasm.Error { offset: at, message: "unknown 0xfc subopcode: 0x${hex(sub.to_u64())}" },
            }
        }
        _ => fail bwasm.Error { offset: at, message: "illegal opcode: 0x${hex(op.to_u64())}" },
    }
}
""")
decode_src = "\n".join(out)

s = decode_src
s = s.replace("-> Instruction fails", "-> bwasm.Instruction fails").replace("let tys: Vec<ValType> = []", "let tys: Vec<bwasm.ValType> = []")
s = s.replace("fail bwasm.Error { offset: at, message: \"unknown 0xfc subopcode: 0x${hex(sub.to_u64())}\" }", "fail error(at, \"unknown 0xfc subopcode: 0x${bwasm.hex(sub.to_u64())}\")")
s = s.replace("fail bwasm.Error { offset: at, message: \"illegal opcode: 0x${hex(op.to_u64())}\" }", "fail error(at, \"illegal opcode: 0x${bwasm.hex(op.to_u64())}\")")
open(OUT + "decode.blood", "w").write("/// The decoder of instructions, generated from the same opcode table as [[bwasm.Instruction]].\nnamespace bwasm.read\n\n" + s)

TY = {"i":".I32","I":".I64","f":".F32","F":".F64"}
out = ["""/// Tables of the validator, generated from the same opcode table as [[bwasm.Instruction]].
namespace bwasm.check

/// The operand types of a numeric instruction: `n` operands of type `a` (both of the same type
/// when `n` is 2), and one result of type `r`.
@derive(Copy)
pub struct NumSig {
    pub n: u8
    pub a: bwasm.ValType
    pub r: bwasm.ValType
}

/// The signature of `ins` when it is a numeric instruction with no immediates.
pub fn numeric(ins: bwasm.Instruction) -> Option<NumSig> {
    match ins {"""]
groups = {}
for t in T:
    s = t['sig']
    if isinstance(s, str):
        groups.setdefault(s, []).append(t['v'])
for s, vs in groups.items():
    params, res = s.split("->")
    n = len(params)
    pat = " | ".join("." + v for v in vs)
    out.append(f"        {pat} => .Some(NumSig {{ n: {n}, a: {TY[params[0]]}, r: {TY[res]} }}),")
out.append("        _ => .None,\n    }\n}\n")
out.append("""/// A load or a store: its immediate, the type it reads or writes, whether it stores, and the
/// largest alignment it allows (log2 of its access size).
@derive(Copy)
pub struct MemOp {
    pub memarg: bwasm.MemArg
    pub ty: bwasm.ValType
    pub store: bool
    pub max_align: u32
}

/// The memory access of `ins` when it is a load or a store.
pub fn memory_access(ins: bwasm.Instruction) -> Option<MemOp> {
    match ins {""")
for t in T:
    s = t['sig']
    if isinstance(s, tuple):
        kind, ty, a = s
        out.append(f"        .{t['v']}(m) => .Some(MemOp {{ memarg: m, ty: {TY[ty]}, store: {'true' if kind=='store' else 'false'}, max_align: {a} }}),")
out.append("        _ => .None,\n    }\n}\n")
def vname(t):
    if t['v'] == "TypedSelect": return None
    return "visit_" + t['w'].replace(".", "_")
out.append("""/// The name `wasmparser` gives the visitor of `ins` (`visit_i32_add`), which its message for a
/// non-constant operator in a constant expression repeats.
pub fn visit_name(ins: bwasm.Instruction) -> str {
    match ins {""")
for t in T:
    k = t['imm']
    if t['v'] == "TypedSelect":
        out.append("        .TypedSelect(tys) => if tys.len() == 1 { \"visit_typed_select\" } else { \"visit_typed_select_multi\" },")
        continue
    if k == "none": p = f".{t['v']}"
    elif k == "labels": p = f".{t['v']}(_, _)"
    elif k in ("callind","memcopy","meminit","tableinit","tablecopy"): p = f".{t['v']} {{ .. }}"
    else: p = f".{t['v']}(_)"
    out.append(f"        {p} => \"{vname(t)}\",")
out.append("    }\n}\n")
open(OUT + "check_tables.blood","w").write("\n".join(out))

# Emits the body of the "every instruction" case in Rust (wasm-encoder) and Blood.
rust, blood = [], []
memi = 0
for t in T:
    k = t['imm']; m = t['m']
    if k == "none": r = b = f"{m}()"
    elif k == "bt":
        if m == "block": r, b = "block(BlockType::Empty)", "block(.Empty)"
        elif m == "loop_": r, b = "loop_(BlockType::Result(ValType::F64))", "loop_(.Result(.F64))"
        else: r, b = "if_(BlockType::FunctionType(2))", "if_(.FunctionType(2))"
    elif k == "label": r = b = f"{m}(1)"
    elif k == "labels": r, b = "br_table([0, 5, 130], 2)", "br_table([0, 5, 130], 2)"
    elif k == "func": r = b = f"{m}(129)"
    elif k == "callind": r = b = f"{m}(1, 2)"
    elif k in ("local","global"): r = b = f"{m}(3)"
    elif k == "table": r = b = f"{m}(5)"
    elif k == "memarg":
        memi += 1
        align = t['sig'][2]; mem = memi % 2; off = memi * 17
        r = f"{m}(MemArg {{ offset: {off}, align: {align}, memory_index: {mem} }})"
        b = f"{m}(MemArg {{ offset: {off}, align: {align}, memory_index: {mem} }})"
    elif k == "mem": r = b = f"{m}(1)"
    elif k == "i32": r = b = f"{m}(-12345)"
    elif k == "i64": r = b = f"{m}(-1234567890123)"
    elif k == "f32": r, b = "f32_const(1.5f32.into())", "f32_const(1.5)"
    elif k == "f64": r, b = "f64_const((-2.25f64).into())", "f64_const(-2.25)"
    elif k == "tys": r, b = "typed_select_multi(&[ValType::I32, ValType::FUNCREF])", "typed_select_multi([.I32, .Ref(FUNCREF)])"
    elif k == "heap": r, b = "ref_null(HeapType::FUNC)", "ref_null(HEAP_FUNC)"
    elif k == "memcopy": r = b = "memory_copy(1, 0)"
    elif k == "meminit": r = b = "memory_init(0, 2)"
    elif k == "data": r = b = f"{m}(3)"
    elif k == "tableinit": r = b = "table_init(1, 4)"
    elif k == "elem": r = b = f"{m}(5)"
    elif k == "tablecopy": r = b = "table_copy(2, 3)"
    rust.append(f"    s.{r};"); blood.append(f"    s.{b}")
rust.append("    s.typed_select(ValType::EXTERNREF);"); blood.append("    s.typed_select(.Ref(EXTERNREF))")
open(HERE + "fixtures/src/all_instructions.rs","w").write("{\n" + "\n".join(rust)+"\n}\n")
open(HERE + "all_instructions.blood.txt","w").write("\n".join(blood)+"\n")
