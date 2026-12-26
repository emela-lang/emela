//! Reading and writing a whole file through the descriptor's streams.

use super::*;

// The size belongs to the open descriptor, even if the path has since been replaced.
fn read_capacity(b: &mut Builder<'_>, ins: &mut InstructionSink, fd: u32, cap: u32) {
    // The result payload starts at 8. The descriptor-type variant takes 16 bytes
    // (its other case carries an option<string>), then comes the u64 link count.
    const SIZE: u32 = 8 + 16 + 8;
    let p = plan(b);
    let stat = import(
        b,
        "[async-lower][method]descriptor.stat",
        vec![ValType::I32; 2],
        vec![ValType::I32],
    );
    ins.local_get(fd);
    ins.i32_const(p.buf as i32);
    ins.call(stat);
    ins.call(b.rt("fs_await"));
    // A failed size query is not a failed read. Keep the small buffer in that case.
    ins.i32_const(2);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.i32_const(p.buf as i32);
    ins.i32_load8_u(mem(0, 1));
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.i32_const(p.buf as i32);
    ins.i32_load8_u(mem(8, 1));
    ins.i32_const(DT_DIRECTORY);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    read_error(ins, p, E_IS_DIR);
    ins.end();
    ins.i32_const(p.buf as i32);
    ins.i64_load(mem(SIZE, 8));
    ins.i64_const(i32::MAX as i64);
    ins.i64_gt_u();
    ins.if_(BlockType::Empty);
    read_error(ins, p, E_FAILURE);
    ins.end();
    // Leave room for one more byte so a full file needs no second allocation to see EOF.
    ins.i32_const(p.buf as i32);
    ins.i32_load(mem(SIZE, 4));
    ins.i32_const(1);
    ins.i32_add();
    ins.local_set(cap);
    ins.end();
    ins.end();
}

fn read_error(ins: &mut InstructionSink, p: Plan, code: i32) {
    ins.i32_const(p.err as i32);
    ins.i32_const(code);
    ins.i32_store(mem(0, 4));
    ins.i32_const(0);
    ins.return_();
}

fn payload(ins: &mut InstructionSink, buffer: u32) {
    ins.local_get(buffer);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
}

/// `fs_read_all(fd, binary)`: the file contents, or 0 with `err` set.
pub(super) fn read_all(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const BINARY: u32 = 1;
    const BUF: u32 = 2;
    const CAP: u32 = 3;
    const LEN: u32 = 4;
    const CHUNK: u32 = 5;
    const CODE: u32 = 6;
    const AMOUNT: u32 = 7;
    const STATUS: u32 = 8;
    const STREAM: u32 = 9;
    const FUTURE: u32 = 10;
    const S: u32 = 11;
    let p = plan(b);
    let read_via = import(
        b,
        "[method]descriptor.read-via-stream",
        vec![ValType::I32, ValType::I64, ValType::I32],
        Vec::new(),
    );
    let stream_read = import(
        b,
        "[async-lower][stream-read-0][method]descriptor.read-via-stream",
        vec![ValType::I32; 3],
        vec![ValType::I32],
    );
    let future_read = import(
        b,
        "[async-lower][future-read-1][method]descriptor.read-via-stream",
        vec![ValType::I32; 2],
        vec![ValType::I32],
    );
    let drop_stream = import(
        b,
        "[stream-drop-readable-0][method]descriptor.read-via-stream",
        vec![ValType::I32],
        Vec::new(),
    );
    let drop_future = import(
        b,
        "[future-drop-readable-1][method]descriptor.read-via-stream",
        vec![ValType::I32],
        Vec::new(),
    );
    let wait_code = b.rt("fs_wait_code");
    let new = b.rt("str_new");
    let drop_buffer = b.rt("drop");
    let classify = b.rt("fs_classify");
    let utf8 = b.rt("fs_utf8");
    ins.i32_const(4096);
    ins.local_set(CAP);
    // Size text reads too. Keeping the last oversized growth buffer alive as the
    // result can otherwise exhaust a small heap during the following read.
    read_capacity(b, ins, 0, CAP);
    // read-via-stream(fd, 0, buf) -> [stream, future]
    ins.local_get(0);
    ins.i64_const(0);
    ins.i32_const(p.buf as i32);
    ins.call(read_via);
    ins.i32_const(p.buf as i32);
    ins.i32_load(mem(0, 4));
    ins.local_set(STREAM);
    ins.i32_const((p.buf + 4) as i32);
    ins.i32_load(mem(0, 4));
    ins.local_set(FUTURE);
    // Bytes and String have the same layout. Read into an unshared object, then record
    // the actual length before handing it to the caller.
    ins.local_get(CAP);
    ins.i64_extend_i32_u();
    ins.call(new);
    ins.local_set(BUF);
    ins.i32_const(0);
    ins.local_set(LEN);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(LEN);
    ins.local_get(CAP);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    // Growth is possible even after stat. Cap the next request at 2^31 (one probe byte).
    ins.local_get(CAP);
    ins.i32_const(1 << 30);
    ins.i32_lt_u();
    ins.if_(BlockType::Result(ValType::I32));
    ins.local_get(CAP);
    ins.i32_const(1);
    ins.i32_shl();
    ins.else_();
    ins.i32_const(i32::MIN);
    ins.end();
    ins.local_tee(CAP);
    ins.i64_extend_i32_u();
    ins.call(new);
    ins.local_set(S);
    payload(ins, S);
    payload(ins, BUF);
    ins.local_get(LEN);
    ins.memory_copy(0, 0);
    ins.local_get(BUF);
    ins.call(drop_buffer);
    ins.local_get(S);
    ins.local_set(BUF);
    ins.end();
    // chunk = min(cap - len, MAX_COUNT)
    ins.local_get(CAP);
    ins.local_get(LEN);
    ins.i32_sub();
    ins.local_set(CHUNK);
    ins.local_get(CHUNK);
    ins.i32_const(MAX_COUNT);
    ins.local_get(CHUNK);
    ins.i32_const(MAX_COUNT);
    ins.i32_lt_u();
    ins.select();
    ins.local_set(CHUNK);
    ins.local_get(STREAM);
    payload(ins, BUF);
    ins.local_get(LEN);
    ins.i32_add();
    ins.local_get(CHUNK);
    ins.call(stream_read);
    ins.local_set(CODE);
    ins.local_get(CODE);
    ins.i32_const(-1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(STREAM);
    ins.call(wait_code);
    ins.local_set(CODE);
    ins.end();
    ins.local_get(CODE);
    ins.i32_const(4);
    ins.i32_shr_u();
    ins.local_set(AMOUNT);
    ins.local_get(CODE);
    ins.i32_const(0xF);
    ins.i32_and();
    ins.local_set(STATUS);
    ins.local_get(LEN);
    ins.local_get(AMOUNT);
    ins.i32_add();
    ins.local_tee(LEN);
    ins.i32_const(i32::MAX);
    ins.i32_gt_u();
    ins.if_(BlockType::Empty);
    ins.local_get(STREAM);
    ins.call(drop_stream);
    ins.local_get(FUTURE);
    ins.call(drop_future);
    ins.local_get(BUF);
    ins.call(drop_buffer);
    read_error(ins, p, E_FAILURE);
    ins.end();
    ins.local_get(STATUS);
    ins.i32_const(0);
    ins.i32_ne();
    ins.br_if(1);
    ins.br(0);
    ins.end();
    ins.end();
    // The future carries the read error, if any.
    ins.local_get(FUTURE);
    ins.i32_const(p.buf as i32);
    ins.call(future_read);
    ins.local_set(CODE);
    ins.local_get(CODE);
    ins.i32_const(-1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(FUTURE);
    ins.call(wait_code);
    ins.local_set(CODE);
    ins.end();
    future_result(ins, p, CODE, OP_READ, classify);
    ins.local_get(STREAM);
    ins.call(drop_stream);
    ins.local_get(FUTURE);
    ins.call(drop_future);
    // Only the text operation asks for validation.
    ins.i32_const(p.err as i32);
    ins.i32_load(mem(0, 4));
    ins.local_get(BINARY);
    ins.i32_or();
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    payload(ins, BUF);
    ins.local_get(LEN);
    ins.call(utf8);
    ins.i32_eqz();
    ins.if_(BlockType::Empty);
    ins.i32_const(p.err as i32);
    ins.i32_const(E_INVALID_TEXT);
    ins.i32_store(mem(0, 4));
    ins.end();
    ins.end();
    ins.i32_const(p.err as i32);
    ins.i32_load(mem(0, 4));
    ins.if_(BlockType::Empty);
    ins.local_get(BUF);
    ins.call(drop_buffer);
    ins.i32_const(0);
    ins.return_();
    ins.end();
    ins.local_get(BUF);
    ins.local_get(LEN);
    ins.i32_store(mem(HDR, 4));
    ins.local_get(BUF);
}

/// `fs_write_all(fd, data, append)`: writes the bytes of a Bytes or a String.
pub(super) fn write_all(b: &mut Builder<'_>, ins: &mut InstructionSink) {
    const PACKED: u32 = 3;
    const READER: u32 = 4;
    const WRITER: u32 = 5;
    const FUTURE: u32 = 6;
    const PTR: u32 = 7;
    const REM: u32 = 8;
    const CHUNK: u32 = 9;
    const CODE: u32 = 10;
    const AMOUNT: u32 = 11;
    const STATUS: u32 = 12;
    let p = plan(b);
    let stream_new = import(
        b,
        "[stream-new-0][method]descriptor.write-via-stream",
        Vec::new(),
        vec![ValType::I64],
    );
    let write_via = import(
        b,
        "[method]descriptor.write-via-stream",
        vec![ValType::I32, ValType::I32, ValType::I64],
        vec![ValType::I32],
    );
    let append_via = import(
        b,
        "[method]descriptor.append-via-stream",
        vec![ValType::I32; 2],
        vec![ValType::I32],
    );
    let append_stream_new = import(
        b,
        "[stream-new-0][method]descriptor.append-via-stream",
        Vec::new(),
        vec![ValType::I64],
    );
    let stream_write = import(
        b,
        "[async-lower][stream-write-0][method]descriptor.write-via-stream",
        vec![ValType::I32; 3],
        vec![ValType::I32],
    );
    let drop_writer = import(
        b,
        "[stream-drop-writable-0][method]descriptor.write-via-stream",
        vec![ValType::I32],
        Vec::new(),
    );
    let future_read = import(
        b,
        "[async-lower][future-read-1][method]descriptor.write-via-stream",
        vec![ValType::I32; 2],
        vec![ValType::I32],
    );
    let drop_future = import(
        b,
        "[future-drop-readable-1][method]descriptor.write-via-stream",
        vec![ValType::I32],
        Vec::new(),
    );
    let append_stream_write = import(
        b,
        "[async-lower][stream-write-0][method]descriptor.append-via-stream",
        vec![ValType::I32; 3],
        vec![ValType::I32],
    );
    let append_drop_writer = import(
        b,
        "[stream-drop-writable-0][method]descriptor.append-via-stream",
        vec![ValType::I32],
        Vec::new(),
    );
    let append_future_read = import(
        b,
        "[async-lower][future-read-1][method]descriptor.append-via-stream",
        vec![ValType::I32; 2],
        vec![ValType::I32],
    );
    let append_drop_future = import(
        b,
        "[future-drop-readable-1][method]descriptor.append-via-stream",
        vec![ValType::I32],
        Vec::new(),
    );
    let wait_code = b.rt("fs_wait_code");
    let classify = b.rt("fs_classify");
    // A fresh stream for the bytes; the readable end goes to the host.
    ins.local_get(2);
    ins.if_(BlockType::Result(ValType::I64));
    ins.call(append_stream_new);
    ins.else_();
    ins.call(stream_new);
    ins.end();
    ins.local_set(PACKED);
    ins.local_get(PACKED);
    ins.i32_wrap_i64();
    ins.local_set(READER);
    ins.local_get(PACKED);
    ins.i64_const(32);
    ins.i64_shr_u();
    ins.i32_wrap_i64();
    ins.local_set(WRITER);
    ins.local_get(2);
    ins.if_(BlockType::Empty);
    ins.local_get(0);
    ins.local_get(READER);
    ins.call(append_via);
    ins.local_set(FUTURE);
    ins.else_();
    ins.local_get(0);
    ins.local_get(READER);
    ins.i64_const(0);
    ins.call(write_via);
    ins.local_set(FUTURE);
    ins.end();
    ins.local_get(1);
    ins.i32_const((HDR + 4) as i32);
    ins.i32_add();
    ins.local_set(PTR);
    ins.local_get(1);
    ins.i32_load(mem(HDR, 4));
    ins.local_set(REM);
    ins.block(BlockType::Empty);
    ins.loop_(BlockType::Empty);
    ins.local_get(REM);
    ins.i32_const(MAX_COUNT);
    ins.local_get(REM);
    ins.i32_const(MAX_COUNT);
    ins.i32_lt_u();
    ins.select();
    ins.local_set(CHUNK);
    ins.local_get(2);
    ins.if_(BlockType::Result(ValType::I32));
    ins.local_get(WRITER);
    ins.local_get(PTR);
    ins.local_get(CHUNK);
    ins.call(append_stream_write);
    ins.else_();
    ins.local_get(WRITER);
    ins.local_get(PTR);
    ins.local_get(CHUNK);
    ins.call(stream_write);
    ins.end();
    ins.local_set(CODE);
    ins.local_get(CODE);
    ins.i32_const(-1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(WRITER);
    ins.call(wait_code);
    ins.local_set(CODE);
    ins.end();
    ins.local_get(CODE);
    ins.i32_const(4);
    ins.i32_shr_u();
    ins.local_set(AMOUNT);
    ins.local_get(CODE);
    ins.i32_const(0xF);
    ins.i32_and();
    ins.local_set(STATUS);
    ins.local_get(REM);
    ins.local_get(AMOUNT);
    ins.i32_sub();
    ins.local_set(REM);
    ins.local_get(PTR);
    ins.local_get(AMOUNT);
    ins.i32_add();
    ins.local_set(PTR);
    ins.local_get(STATUS);
    ins.i32_const(0);
    ins.i32_ne();
    ins.br_if(1);
    ins.local_get(REM);
    ins.i32_eqz();
    ins.br_if(1);
    ins.local_get(AMOUNT);
    ins.i32_eqz();
    ins.br_if(1);
    ins.br(0);
    ins.end();
    ins.end();
    ins.local_get(2);
    ins.if_(BlockType::Empty);
    ins.local_get(WRITER);
    ins.call(append_drop_writer);
    ins.else_();
    ins.local_get(WRITER);
    ins.call(drop_writer);
    ins.end();
    // The future carries the write error, if any.
    ins.local_get(2);
    ins.if_(BlockType::Result(ValType::I32));
    ins.local_get(FUTURE);
    ins.i32_const(p.buf as i32);
    ins.call(append_future_read);
    ins.else_();
    ins.local_get(FUTURE);
    ins.i32_const(p.buf as i32);
    ins.call(future_read);
    ins.end();
    ins.local_set(CODE);
    ins.local_get(CODE);
    ins.i32_const(-1);
    ins.i32_eq();
    ins.if_(BlockType::Empty);
    ins.local_get(FUTURE);
    ins.call(wait_code);
    ins.local_set(CODE);
    ins.end();
    future_result(ins, p, CODE, OP_WRITE, classify);
    ins.local_get(2);
    ins.if_(BlockType::Empty);
    ins.local_get(FUTURE);
    ins.call(append_drop_future);
    ins.else_();
    ins.local_get(FUTURE);
    ins.call(drop_future);
    ins.end();
}
