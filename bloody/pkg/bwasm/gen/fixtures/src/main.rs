//! Builds modules with wasm-encoder 0.261.0 and prints them as Blood fixtures.
use std::borrow::Cow;
use wasm_encoder::*;

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

fn all_instructions(s: &mut InstructionSink) {
include!("all_instructions.rs");
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let mut out = Vec::new();
    out.push(("empty", Module::new().finish()));

    // types
    {
        let mut m = Module::new();
        let mut t = TypeSection::new();
        t.ty().function([], []);
        t.ty().function([ValType::I32, ValType::I64, ValType::F32, ValType::F64, ValType::V128], [ValType::FUNCREF, ValType::EXTERNREF]);
        t.ty().function([
            ValType::Ref(RefType { nullable: false, heap_type: HeapType::FUNC }),
            ValType::Ref(RefType { nullable: true, heap_type: HeapType::Concrete(0) }),
            ValType::Ref(RefType { nullable: false, heap_type: HeapType::Concrete(200) }),
            ValType::Ref(RefType { nullable: true, heap_type: HeapType::Abstract { shared: true, ty: AbstractHeapType::Any } }),
            ValType::Ref(RefType { nullable: false, heap_type: HeapType::Exact(3) }),
        ], [ValType::Ref(RefType { nullable: true, heap_type: HeapType::Abstract { shared: false, ty: AbstractHeapType::NoFunc } })]);
        let mut abs = Vec::new();
        for ty in [AbstractHeapType::Func, AbstractHeapType::Extern, AbstractHeapType::Any, AbstractHeapType::None, AbstractHeapType::NoExtern, AbstractHeapType::NoFunc, AbstractHeapType::Eq, AbstractHeapType::Struct, AbstractHeapType::Array, AbstractHeapType::I31, AbstractHeapType::Exn, AbstractHeapType::NoExn, AbstractHeapType::Cont, AbstractHeapType::NoCont] {
            abs.push(ValType::Ref(RefType { nullable: true, heap_type: HeapType::Abstract { shared: false, ty } }));
        }
        t.ty().function(abs, []);
        let mut ft = FuncType::new([ValType::I32], [ValType::I32, ValType::I64]);
        t.ty().func_type(&ft);
        ft = FuncType::new([], []);
        let _ = ft;
        m.section(&t);
        out.push(("types", m.finish()));
    }

    // imports
    {
        let mut m = Module::new();
        let mut i = ImportSection::new();
        i.import("env", "f", EntityType::Function(0));
        i.import("env", "t0", TableType { element_type: RefType::FUNCREF, table64: false, minimum: 1, maximum: None, shared: false });
        i.import("env", "t1", TableType { element_type: RefType::EXTERNREF, table64: true, minimum: 0, maximum: Some(10), shared: false });
        i.import("env", "m0", MemoryType { minimum: 1, maximum: Some(2), memory64: false, shared: true, page_size_log2: None });
        i.import("env", "m1", MemoryType { minimum: 300, maximum: None, memory64: true, shared: false, page_size_log2: Some(0) });
        i.import("env", "g0", GlobalType { val_type: ValType::I32, mutable: false, shared: false });
        i.import("env", "g1", GlobalType { val_type: ValType::F64, mutable: true, shared: true });
        i.import("env", "tag", EntityType::Tag(TagType { kind: TagKind::Exception, func_type_idx: 7 }));
        i.import("wasi:cli/environment@0.2.0", "get-environment", EntityType::Function(130));
        i.imports(Imports::Compact1 { module: "c1", items: Cow::Owned(vec![
            ImportCompact { name: "a", ty: EntityType::Function(1) },
            ImportCompact { name: "b", ty: EntityType::Global(GlobalType { val_type: ValType::I64, mutable: true, shared: false }) },
        ]) });
        i.imports(Imports::Compact2 { module: "c2", ty: EntityType::Function(2), names: Cow::Owned(vec!["x", "y", "z"]) });
        m.section(&i);
        out.push(("imports", m.finish()));
    }

    // functions, tables, memories, tags, globals, exports, start
    {
        let mut m = Module::new();
        let mut f = FunctionSection::new();
        f.function(0); f.function(1); f.function(300);
        m.section(&f);
        let mut t = TableSection::new();
        t.table(TableType { element_type: RefType::FUNCREF, table64: false, minimum: 3, maximum: Some(3), shared: false });
        t.table_with_init(TableType { element_type: RefType { nullable: false, heap_type: HeapType::FUNC }, table64: false, minimum: 1, maximum: None, shared: false }, &ConstExpr::ref_func(0));
        m.section(&t);
        let mut mem = MemorySection::new();
        mem.memory(MemoryType { minimum: 17, maximum: None, memory64: false, shared: false, page_size_log2: None });
        mem.memory(MemoryType { minimum: 0, maximum: Some(65536), memory64: false, shared: false, page_size_log2: None });
        m.section(&mem);
        let mut tags = TagSection::new();
        tags.tag(TagType { kind: TagKind::Exception, func_type_idx: 0 });
        m.section(&tags);
        let mut g = GlobalSection::new();
        let gt = |v, mutable| GlobalType { val_type: v, mutable, shared: false };
        g.global(gt(ValType::I32, true), &ConstExpr::i32_const(-1));
        g.global(gt(ValType::I64, false), &ConstExpr::i64_const(i64::MIN));
        g.global(gt(ValType::F32, false), &ConstExpr::f32_const(1.5f32.into()));
        g.global(gt(ValType::F64, false), &ConstExpr::f64_const((-0.0f64).into()));
        g.global(gt(ValType::I32, false), &ConstExpr::global_get(0));
        g.global(gt(ValType::FUNCREF, false), &ConstExpr::ref_null(HeapType::FUNC));
        g.global(gt(ValType::FUNCREF, false), &ConstExpr::ref_func(3));
        g.global(gt(ValType::I32, false), &ConstExpr::extended([Instruction::I32Const(1), Instruction::I32Const(2), Instruction::I32Add]));
        g.global(gt(ValType::I64, false), &ConstExpr::i64_const(5).with_i64_const(6).with_i64_mul().with_global_get(1).with_i64_sub());
        g.global(gt(ValType::I32, false), &ConstExpr::i32_const(i32::MAX).with_i32_const(i32::MIN).with_i32_sub().with_i32_const(64).with_i32_mul().with_i32_const(-65).with_i32_add());
        g.global(gt(ValType::I64, false), &ConstExpr::i64_const(i64::MAX).with_i64_const(-1).with_i64_add());
        g.raw(&[0x7f, 0x00, 0x41, 0x2a, 0x0b]);
        m.section(&g);
        let mut e = ExportSection::new();
        e.export("f", ExportKind::Func, 0);
        e.export("table", ExportKind::Table, 1);
        e.export("memory", ExportKind::Memory, 0);
        e.export("global", ExportKind::Global, 200);
        e.export("tag", ExportKind::Tag, 0);
        e.export("ünïcödé ✓", ExportKind::Func, 2);
        m.section(&e);
        m.section(&StartSection { function_index: 1 });
        let mut c = CodeSection::new();
        for _ in 0..3 {
            let mut f = Function::new([]);
            f.instructions().end();
            c.function(&f);
        }
        m.section(&c);
        out.push(("definitions", m.finish()));
    }

    // elements
    {
        let mut m = Module::new();
        let mut e = ElementSection::new();
        let off = ConstExpr::i32_const(0);
        e.active(None, &off, Elements::Functions(Cow::Owned(vec![0, 1, 2])));
        e.active(Some(0), &ConstExpr::i32_const(3), Elements::Functions(Cow::Owned(vec![4])));
        e.active(Some(2), &ConstExpr::global_get(0), Elements::Functions(Cow::Owned(vec![])));
        e.active(None, &off, Elements::Expressions(RefType::FUNCREF, Cow::Owned(vec![ConstExpr::ref_func(1), ConstExpr::ref_null(HeapType::FUNC)])));
        e.active(None, &off, Elements::Expressions(RefType::EXTERNREF, Cow::Owned(vec![ConstExpr::ref_null(HeapType::EXTERN)])));
        e.active(Some(1), &ConstExpr::i32_const(10), Elements::Expressions(RefType::FUNCREF, Cow::Owned(vec![ConstExpr::ref_func(2)])));
        e.passive(Elements::Functions(Cow::Owned(vec![5, 6])));
        e.passive(Elements::Expressions(RefType { nullable: false, heap_type: HeapType::FUNC }, Cow::Owned(vec![ConstExpr::ref_func(7)])));
        e.declared(Elements::Functions(Cow::Owned(vec![8])));
        e.declared(Elements::Expressions(RefType::FUNCREF, Cow::Owned(vec![ConstExpr::ref_func(9)])));
        e.segment(ElementSegment { mode: ElementMode::Active { table: Some(0), offset: &ConstExpr::i32_const(0) }, elements: Elements::Functions(Cow::Owned(vec![1, 2])) });
        e.raw(&[0x01, 0x00, 0x01, 0x00]);
        m.section(&e);
        out.push(("elements", m.finish()));
    }

    // data
    {
        let mut m = Module::new();
        m.section(&DataCountSection { count: 6 });
        let mut d = DataSection::new();
        d.active(0, &ConstExpr::i32_const(1024), b"hello".iter().copied());
        d.active(3, &ConstExpr::i64_const(8), [0u8, 1, 2, 255].iter().copied());
        d.passive(b"passive".iter().copied());
        d.passive(std::iter::empty());
        d.segment(DataSegment { mode: DataSegmentMode::Active { memory_index: 0, offset: &ConstExpr::global_get(0) }, data: vec![7u8; 200] });
        d.raw(&[0x01, 0x00]);
        m.section(&d);
        out.push(("data", m.finish()));
    }

    // custom and raw sections
    {
        let mut m = Module::new();
        m.section(&CustomSection { name: Cow::Borrowed("name"), data: Cow::Borrowed(&[1, 2, 3]) });
        m.section(&CustomSection { name: Cow::Borrowed(""), data: Cow::Owned(vec![9u8; 130]) });
        m.section(&RawCustomSection(&[0x05, 0x03, b'a', b'b', b'c', 0xff]));
        m.section(&RawSection { id: 99, data: &[1, 2] });
        out.push(("custom", m.finish()));
    }

    // locals
    {
        let mut m = Module::new();
        let mut fs = FunctionSection::new();
        for _ in 0..5 { fs.function(0); }
        m.section(&fs);
        let mut c = CodeSection::new();
        let mut f = Function::new([]);
        f.instructions().end();
        c.function(&f);
        let mut f = Function::new([(1, ValType::I32), (200, ValType::I64), (1, ValType::FUNCREF), (0, ValType::F32)]);
        f.instructions().end();
        c.function(&f);
        let mut f = Function::new_with_locals_types([ValType::I32, ValType::I32, ValType::I64, ValType::F32, ValType::F32, ValType::F32, ValType::I32, ValType::I64, ValType::I64]);
        f.instructions().end();
        c.function(&f);
        c.raw(&[0x00, 0x0b]);
        let mut f = Function::new([]);
        f.raw([0x41, 0x00]);
        f.instruction(&Instruction::Drop);
        f.instructions().end();
        c.function(&f);
        m.section(&c);
        out.push(("locals", m.finish()));
    }

    // every instruction
    {
        let mut m = Module::new();
        let mut fs = FunctionSection::new();
        fs.function(0);
        m.section(&fs);
        let mut c = CodeSection::new();
        let mut f = Function::new([(2, ValType::I32)]);
        all_instructions(&mut f.instructions());
        f.instructions().end();
        c.function(&f);
        m.section(&c);
        out.push(("instructions", m.finish()));
    }

    // LEB128 boundaries
    {
        let mut m = Module::new();
        let mut fs = FunctionSection::new();
        fs.function(0);
        m.section(&fs);
        let mut c = CodeSection::new();
        let mut f = Function::new([]);
        {
            let mut s = f.instructions();
            for v in [0i32, -1, 1, 63, 64, -64, -65, 127, 128, -128, -129, 8191, 8192, -8192, -8193, i32::MAX, i32::MIN] { s.i32_const(v); }
            for v in [0i64, -1, 63, 64, -64, -65, 1 << 31, -(1 << 31), (1 << 31) - 1, i64::MAX, i64::MIN, 1 << 62, -(1 << 62)] { s.i64_const(v); }
            for v in [0u32, 127, 128, 16383, 16384, 2097151, 2097152, 268435455, 268435456, u32::MAX] { s.br(v); }
            for (off, align, mem) in [(0u64, 0u32, 0u32), (u32::MAX as u64, 3, 0), (u64::MAX, 2, 1), (1 << 32, 1, 200), (127, 63, 128)] {
                s.i32_load(MemArg { offset: off, align, memory_index: mem });
            }
            for bits in [0x7fc00001u32, 0xff800000, 0x80000000, 0] { s.f32_const(Ieee32::new(bits)); }
            for bits in [0x7ff8000000000001u64, 0xfff0000000000000, 0x8000000000000000, 1] { s.f64_const(Ieee64::new(bits)); }
            for i in [0u32, 63, 64, 100000, u32::MAX] { s.block(BlockType::FunctionType(i)); }
            s.end();
        }
        c.function(&f);
        m.section(&c);
        out.push(("leb", m.finish()));
    }

    // a module shaped like a compiler's output
    {
        let mut module = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([ValType::I32, ValType::I32], [ValType::I32]);
        types.ty().function([], []);
        types.ty().function([ValType::I32], [ValType::I64]);
        module.section(&types);
        let mut imports = ImportSection::new();
        imports.import("wasi:cli/exit@0.2.0", "exit", EntityType::Function(2));
        module.section(&imports);
        let mut functions = FunctionSection::new();
        functions.function(0);
        functions.function(1);
        functions.function(2);
        module.section(&functions);
        let mut table = TableSection::new();
        table.table(TableType { element_type: RefType::FUNCREF, table64: false, minimum: 2, maximum: Some(2), shared: false });
        module.section(&table);
        let mut memories = MemorySection::new();
        memories.memory(MemoryType { minimum: 1, maximum: None, memory64: false, shared: false, page_size_log2: None });
        module.section(&memories);
        let mut globals = GlobalSection::new();
        for i in 0..3 {
            globals.global(GlobalType { val_type: ValType::I32, mutable: true, shared: false }, &ConstExpr::i32_const(if i == 0 { 65536 } else { 0 }));
        }
        module.section(&globals);
        let mut exports = ExportSection::new();
        exports.export("memory", ExportKind::Memory, 0);
        exports.export("[async-lift]wasi:cli/run@0.3.0#run", ExportKind::Func, 2);
        exports.export("cabi_realloc", ExportKind::Func, 1);
        module.section(&exports);
        let mut elements = ElementSection::new();
        elements.segment(ElementSegment { mode: ElementMode::Active { table: Some(0), offset: &ConstExpr::i32_const(0) }, elements: Elements::Functions(Cow::Owned(vec![1, 2])) });
        module.section(&elements);
        let mut code = CodeSection::new();
        let mut f = Function::new([(1, ValType::I32), (1, ValType::I64), (1, ValType::F64)]);
        {
            let ins = &mut f.instructions();
            ins.local_get(0).local_get(1).i32_add().local_tee(2);
            ins.i32_eqz().if_(BlockType::Result(ValType::I32));
            ins.i32_const(0).i32_load(MemArg { offset: 8, align: 2, memory_index: 0 });
            ins.else_().global_get(0).i32_const(1).i32_const(0).call_indirect(0, 0).end().drop();
            ins.block(BlockType::Empty).loop_(BlockType::Empty).local_get(2).br_table([0, 1, 1], 0).end().end();
            ins.i32_const(0).i32_const(16).i32_const(4).memory_copy(0, 0);
            ins.f64_const(0.0.into()).local_set(4).i32_const(7).return_().end();
        }
        code.function(&f);
        let mut f = Function::new([]);
        f.instructions().unreachable().end();
        code.function(&f);
        let mut f = Function::new([]);
        f.instructions().local_get(0).i64_extend_i32_u().drop().local_get(0).call(0).drop().i64_const(0).end();
        code.function(&f);
        module.section(&code);
        let mut data = DataSection::new();
        data.active(0, &ConstExpr::i32_const(0), b"\x00\x01Emitted\n".iter().copied());
        module.section(&data);
        out.push(("program", module.finish()));
    }
    out
}

fn component() -> Vec<u8> {
    let program = cases().into_iter().find(|(n, _)| *n == "program").unwrap().1;
    let mut inner = Component::new();
    inner.section(&ModuleSection(&Module::new()));
    let mut c = Component::new();
    c.section(&CustomSection { name: Cow::Borrowed("component-note"), data: Cow::Borrowed(b"x") });
    c.section(&RawSection { id: 1, data: &program });
    c.section(&NestedComponentSection(&inner));
    c.finish()
}

/// Binaries that the parser rejects: the name, the bytes and wasmparser's error.
fn parse_errors() -> Vec<(&'static str, Vec<u8>)> {
    let h = |s: &str| -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() };
    vec![
        ("bad magic", h("0061736e01000000")),
        ("bad version", h("0061736d02000000")),
        ("truncated header", h("0061736d0100")),
        ("section out of order", h("0061736d01000000030100" /* func */ .to_owned().as_str()).into_iter().chain(h("010100")).collect()),
        ("duplicate section", h("0061736d010000000101000101 00".replace(' ', "").as_str())),
        ("var_u32 too long", h("0061736d0100000001808080808000")),
        ("var_u32 too large", h("0061736d01000000018080808070")),
        ("section past the end", h("0061736d0100000001ff01")),
        ("size mismatch", h("0061736d0100000001050160000000ff")),
        ("bad type form", h("0061736d01000000010401610000")),
        ("bad value type", h("0061736d0100000001050160017000".replace("7000", "0100").as_str())),
        ("bad utf-8 name", h("0061736d010000000003 02 ff fe".replace(' ', "").as_str())),
        ("bad import kind", h("0061736d0100000002070101610162 05 00".replace(' ', "").as_str())),
        ("table flags", h("0061736d0100000004040170 08 00".replace(' ', "").as_str())),
        ("memory flags", h("0061736d010000000503 01 10 00".replace(' ', "").as_str())),
        ("global flags", h("0061736d0100000006 06 01 7f 04 41 00 0b".replace(' ', "").as_str())),
        ("element flags", h("0061736d0100000009 03 01 08 00".replace(' ', "").as_str())),
        ("data flags", h("0061736d010000000b 03 01 03 00".replace(' ', "").as_str())),
        ("functions without code", h("0061736d01000000010401600000 030201 00".replace(' ', "").as_str())),
        ("code without functions", h("0061736d010000000a04010200 0b".replace(' ', "").as_str())),
        ("function and code counts", h("0061736d01000000010401600000 0303020000 0a0401 02000b".replace(' ', "").as_str())),
        ("data count mismatch", h("0061736d010000000c0102 0b0401 0100 00".replace(' ', "").as_str())),
        ("data count without data", h("0061736d010000000c0101".replace(' ', "").as_str())),
        ("illegal opcode", h("0061736d01000000010401600000 03020100 0a05010300 ff0b".replace(' ', "").as_str())),
        ("unknown 0xfc subopcode", h("0061736d01000000010401600000 03020100 0a0601040 0fc 7f0b".replace(' ', "").as_str())),
        ("truncated body", h("0061736d01000000010401600000 03020100 0a050108 00410b".replace(' ', "").as_str())),
        ("alignment too large", h("0061736d0100000001050160 00 017f 03020100 0a0a0108 004100 2880 01 00 0b".replace(' ', "").as_str())),
        ("start content", h("0061736d01000000 0802 0000".replace(' ', "").as_str())),
        ("magic instead of a section", h("0061736d010000000061736d01000000")),
        ("malformed section id", h("0061736d01000000 8000".replace(' ', "").as_str())),
    ]
}


/// The pieces of a test module; `env()` gives the usual ones.
struct Env {
    types: Vec<(Vec<ValType>, Vec<ValType>)>,
    imports: Vec<(&'static str, EntityType)>,
    funcs: Vec<u32>,
    tables: Vec<TableType>,
    memories: Vec<MemoryType>,
    globals: Vec<(GlobalType, ConstExpr)>,
    exports: Vec<(&'static str, ExportKind, u32)>,
    start: Option<u32>,
    elements: Vec<ElementSegment<'static>>,
    data_count: Option<u32>,
    bodies: Vec<Function>,
    data: Vec<(Option<(u32, ConstExpr)>, Vec<u8>)>,
}

fn env() -> Env {
    Env {
        types: vec![(vec![], vec![]), (vec![ValType::I32], vec![ValType::I32]), (vec![ValType::I32, ValType::I64], vec![ValType::I64])],
        imports: vec![],
        funcs: vec![],
        tables: vec![TableType { element_type: RefType::FUNCREF, table64: false, minimum: 2, maximum: None, shared: false }],
        memories: vec![MemoryType { minimum: 1, maximum: None, memory64: false, shared: false, page_size_log2: None }],
        globals: vec![
            (GlobalType { val_type: ValType::I32, mutable: true, shared: false }, ConstExpr::i32_const(0)),
            (GlobalType { val_type: ValType::I64, mutable: false, shared: false }, ConstExpr::i64_const(0)),
        ],
        exports: vec![],
        start: None,
        elements: vec![],
        data_count: Some(1),
        bodies: vec![],
        data: vec![(None, b"abc".to_vec())],
    }
}

impl Env {
    fn func(mut self, ty: u32, locals: Vec<(u32, ValType)>, body: impl FnOnce(&mut InstructionSink)) -> Self {
        let mut f = Function::new(locals);
        body(&mut f.instructions());
        self.funcs.push(ty);
        self.bodies.push(f);
        self
    }
    fn finish(self) -> Vec<u8> {
        let mut m = Module::new();
        let mut t = TypeSection::new();
        for (p, r) in &self.types { t.ty().function(p.clone(), r.clone()); }
        m.section(&t);
        if !self.imports.is_empty() {
            let mut i = ImportSection::new();
            for (n, ty) in &self.imports { i.import("env", n, *ty); }
            m.section(&i);
        }
        let mut f = FunctionSection::new();
        for ty in &self.funcs { f.function(*ty); }
        m.section(&f);
        if !self.tables.is_empty() { let mut t = TableSection::new(); for x in &self.tables { t.table(*x); } m.section(&t); }
        if !self.memories.is_empty() { let mut t = MemorySection::new(); for x in &self.memories { t.memory(*x); } m.section(&t); }
        if !self.globals.is_empty() { let mut g = GlobalSection::new(); for (ty, e) in &self.globals { g.global(*ty, e); } m.section(&g); }
        if !self.exports.is_empty() { let mut e = ExportSection::new(); for (n, k, i) in &self.exports { e.export(n, *k, *i); } m.section(&e); }
        if let Some(s) = self.start { m.section(&StartSection { function_index: s }); }
        if !self.elements.is_empty() { let mut e = ElementSection::new(); for x in self.elements { e.segment(x); } m.section(&e); }
        if let Some(n) = self.data_count { m.section(&DataCountSection { count: n }); }
        let mut c = CodeSection::new();
        for b in &self.bodies { c.function(b); }
        m.section(&c);
        if !self.data.is_empty() {
            let mut d = DataSection::new();
            for (mode, bytes) in &self.data {
                match mode { None => { d.passive(bytes.iter().copied()); } Some((mem, off)) => { d.active(*mem, off, bytes.iter().copied()); } }
            }
            m.section(&d);
        }
        m.finish()
    }
}

fn ma(align: u32, offset: u64, mem: u32) -> MemArg { MemArg { offset, align, memory_index: mem } }

fn leak<T>(x: T) -> &'static T { Box::leak(Box::new(x)) }

/// Modules for the validator: name and bytes. wasmparser decides whether each is valid.
fn validation_cases() -> Vec<(&'static str, Vec<u8>)> {
    let fr = RefType::FUNCREF;
    let er = RefType::EXTERNREF;
    let non_null_func = RefType { nullable: false, heap_type: HeapType::FUNC };
    let mut v: Vec<(&'static str, Vec<u8>)> = Vec::new();
    let mut add = |n: &'static str, b: Vec<u8>| v.push((n, b));
    // ---- function bodies ----
    add("binary operand of the wrong type", env().func(0, vec![], |s| { s.i32_const(1).i64_const(2).i32_add().drop().end(); }).finish());
    add("nothing on the stack", env().func(0, vec![], |s| { s.i32_add().drop().end(); }).finish());
    add("values remaining at the end", env().func(0, vec![], |s| { s.i32_const(1).end(); }).finish());
    add("missing result", env().func(1, vec![], |s| { s.end(); }).finish());
    add("branch depth too large", env().func(0, vec![], |s| { s.block(BlockType::Empty).br(2).end().end(); }).finish());
    add("unknown local", env().func(1, vec![(1, ValType::I64)], |s| { s.local_get(2).drop().local_get(0).end(); }).finish());
    add("local of the wrong type", env().func(1, vec![(1, ValType::I64)], |s| { s.local_get(1).local_set(0).local_get(0).end(); }).finish());
    add("immutable global", env().func(0, vec![], |s| { s.i64_const(0).global_set(1).end(); }).finish());
    add("unknown global", env().func(0, vec![], |s| { s.global_get(9).drop().end(); }).finish());
    add("unknown function", env().func(0, vec![], |s| { s.call(7).end(); }).finish());
    add("call arguments", env().func(0, vec![], |s| { s.i64_const(0).call(1).drop().end(); }).func(1, vec![], |s| { s.local_get(0).end(); }).finish());
    add("call_indirect unknown table", env().func(0, vec![], |s| { s.i32_const(0).call_indirect(5, 0).end(); }).finish());
    add("call_indirect unknown type", env().func(0, vec![], |s| { s.i32_const(0).call_indirect(0, 9).end(); }).finish());
    add("call_indirect through an externref table", { let mut e = env(); e.tables.push(TableType { element_type: er, table64: false, minimum: 1, maximum: None, shared: false }); e }.func(0, vec![], |s| { s.i32_const(0).call_indirect(1, 0).end(); }).finish());
    add("alignment larger than natural", env().func(0, vec![], |s| { s.i32_const(0).i32_load(ma(3, 0, 0)).drop().end(); }).finish());
    add("offset out of range", env().func(0, vec![], |s| { s.i32_const(0).i32_load8_u(ma(0, 1 << 32, 0)).drop().end(); }).finish());
    add("unknown memory", env().func(0, vec![], |s| { s.i32_const(0).i64_load(ma(3, 0, 3)).drop().end(); }).finish());
    add("store value of the wrong type", env().func(0, vec![], |s| { s.i32_const(0).i32_const(0).f64_store(ma(3, 0, 0)).end(); }).finish());
    add("memory.init without a data count", { let mut e = env(); e.data_count = None; e }.func(0, vec![], |s| { s.i32_const(0).i32_const(0).i32_const(0).memory_init(0, 0).end(); }).finish());
    add("data.drop of an unknown segment", env().func(0, vec![], |s| { s.data_drop(4).end(); }).finish());
    add("select operands differ", env().func(0, vec![], |s| { s.i32_const(0).i64_const(0).i32_const(1).select().drop().end(); }).finish());
    add("select of references", env().func(0, vec![], |s| { s.ref_null(HeapType::FUNC).ref_null(HeapType::FUNC).i32_const(1).select().drop().end(); }).finish());
    add("typed select with two types", env().func(0, vec![], |s| { s.i32_const(1).typed_select_multi(&[ValType::I32, ValType::I32]).end(); }).finish());
    add("undeclared function reference", env().func(0, vec![], |s| { s.ref_func(0).drop().end(); }).finish());
    add("ref.is_null of an integer", env().func(0, vec![], |s| { s.i32_const(0).ref_is_null().drop().end(); }).finish());
    add("table.get of an unknown table", env().func(0, vec![], |s| { s.i32_const(0).table_get(3).drop().end(); }).finish());
    add("elem.drop of an unknown segment", env().func(0, vec![], |s| { s.elem_drop(0).end(); }).finish());
    add("table.init type mismatch", { let mut e = env(); e.tables.push(TableType { element_type: er, table64: false, minimum: 1, maximum: None, shared: false }); e.elements.push(ElementSegment { mode: ElementMode::Passive, elements: Elements::Functions(Cow::Owned(vec![0])) }); e }.func(0, vec![], |s| { s.i32_const(0).i32_const(0).i32_const(0).table_init(1, 0).end(); }).finish());
    add("table.copy type mismatch", { let mut e = env(); e.tables.push(TableType { element_type: er, table64: false, minimum: 1, maximum: None, shared: false }); e }.func(0, vec![], |s| { s.i32_const(0).i32_const(0).i32_const(0).table_copy(1, 0).end(); }).finish());
    add("return_call result mismatch", env().func(1, vec![], |s| { s.i32_const(0).i64_const(0).return_call(1).end(); }).func(2, vec![], |s| { s.local_get(1).end(); }).finish());
    add("if without else and a result", env().func(1, vec![], |s| { s.local_get(0).if_(BlockType::Result(ValType::I32)).i32_const(1).end().end(); }).finish());
    add("else outside if", env().func(0, vec![], |s| { s.block(BlockType::Empty).else_().end().end(); }).finish());
    add("operators after the end", env().func(0, vec![], |s| { s.end().nop(); }).finish());
    add("missing end", env().func(0, vec![], |s| { s.block(BlockType::Empty).end(); }).finish());
    add("uninitialized local", env().func(0, vec![(1, ValType::Ref(non_null_func))], |s| { s.local_get(0).drop().end(); }).finish());
    add("local initialized in a block is forgotten after it", { let mut e = env(); e.exports.push(("f", ExportKind::Func, 0)); e }.func(0, vec![(1, ValType::Ref(non_null_func))], |s| { s.block(BlockType::Empty).ref_func(0).local_set(0).end().local_get(0).drop().end(); }).finish());
    add("block type unknown", env().func(0, vec![], |s| { s.block(BlockType::FunctionType(9)).end().end(); }).finish());
    add("br_table arity mismatch", env().func(0, vec![], |s| { s.block(BlockType::Empty).block(BlockType::Result(ValType::I32)).i32_const(0).i32_const(0).br_table([0], 1).end().drop().end().end(); }).finish());
    add("br_if value of the wrong type", env().func(0, vec![], |s| { s.block(BlockType::Result(ValType::I32)).i64_const(0).i32_const(0).br_if(0).drop().i32_const(0).end().drop().end(); }).finish());
    add("loop label takes the loop's parameters", env().func(0, vec![], |s| { s.i32_const(0).loop_(BlockType::FunctionType(1)).i32_const(1).br(0).end().drop().end(); }).finish());
    add("memory64 address of the wrong type", { let mut e = env(); e.memories.push(MemoryType { minimum: 1, maximum: None, memory64: true, shared: false, page_size_log2: None }); e }.func(0, vec![], |s| { s.i32_const(0).i32_load(ma(2, 0, 1)).drop().end(); }).finish());
    add("too many locals", env().func(0, vec![(50001, ValType::I32)], |s| { s.end(); }).finish());
    add("memory.copy length type", { let mut e = env(); e.memories.push(MemoryType { minimum: 1, maximum: None, memory64: true, shared: false, page_size_log2: None }); e }.func(0, vec![], |s| { s.i64_const(0).i64_const(0).i64_const(0).memory_copy(1, 1).i64_const(0).i32_const(0).i64_const(0).memory_copy(1, 0).end(); }).finish());
    add("table.grow value type", env().func(0, vec![], |s| { s.ref_null(HeapType::EXTERN).i32_const(1).table_grow(0).drop().end(); }).finish());
    // ---- valid bodies ----
    add("valid: unreachable makes the stack polymorphic", env().func(1, vec![], |s| { s.unreachable().i32_add().select().end(); }).finish());
    add("valid: multi-value blocks and branches", env().func(2, vec![], |s| { s.local_get(0).local_get(1).block(BlockType::FunctionType(2)).drop().drop().i64_const(1).i32_const(0).br_if(0).end().end(); }).finish());
    add("valid: bulk memory, tables and references", { let mut e = env(); e.tables.push(TableType { element_type: er, table64: false, minimum: 1, maximum: Some(5), shared: false }); e.memories.push(MemoryType { minimum: 1, maximum: Some(1), memory64: true, shared: true, page_size_log2: None }); e.elements.push(ElementSegment { mode: ElementMode::Declared, elements: Elements::Functions(Cow::Owned(vec![0])) }); e }.func(0, vec![(1, ValType::FUNCREF)], |s| {
        s.i32_const(0).i32_const(0).i32_const(3).memory_init(0, 0).data_drop(0);
        s.i64_const(0).i32_const(0).i32_const(3).memory_copy(1, 0);
        s.i32_const(0).i32_const(7).i32_const(3).memory_fill(0);
        s.ref_null(HeapType::EXTERN).i32_const(2).table_grow(1).drop().table_size(1).drop();
        s.i32_const(0).ref_null(HeapType::EXTERN).i32_const(1).table_fill(1);
        s.i32_const(0).i32_const(1).i32_const(1).table_copy(0, 0);
        s.ref_func(0).local_set(0).i32_const(0).local_get(0).table_set(0).i32_const(1).table_get(0).ref_is_null().drop();
        s.local_get(0).local_get(0).i32_const(1).typed_select(ValType::FUNCREF).drop();
        s.memory_size(1).i64_const(1).memory_grow(1).drop().drop();
        s.i64_const(0).i64_load(ma(3, 1 << 40, 1)).drop();
        s.elem_drop(0).end();
    }).finish());
    add("valid: tail calls", env().func(1, vec![], |s| { s.local_get(0).return_call(0 + 1).end(); }).func(1, vec![], |s| { s.local_get(0).i32_const(0).return_call_indirect(0, 1).end(); }).finish());
    add("valid: every numeric instruction", env().func(0, vec![(1, ValType::I32), (1, ValType::I64), (1, ValType::F32), (1, ValType::F64)], |s| {
        s.local_get(0).local_get(0).i32_add().i32_clz().i32_eqz().i64_extend_i32_s().i64_extend32_s().local_get(1).i64_rotl().f64_convert_i64_u().f64_sqrt().i64_trunc_sat_f64_s().i32_wrap_i64().i32_extend8_s().drop();
        s.local_get(2).f32_const(1.0f32.into()).f32_copysign().f64_promote_f32().local_get(3).f64_lt().drop();
        s.local_get(3).i32_trunc_f64_u().f32_convert_i32_s().i32_reinterpret_f32().f32_reinterpret_i32().f64_promote_f32().f32_demote_f64().drop().end();
    }).finish());
    add("valid: if without else keeps its parameters", env().func(1, vec![], |s| { s.local_get(0).local_get(0).if_(BlockType::FunctionType(1)).end().end(); }).finish());
    // ---- module level ----
    add("global init of the wrong type", { let mut e = env(); e.globals.push((GlobalType { val_type: ValType::I32, mutable: false, shared: false }, ConstExpr::i64_const(1))); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("global init not constant", { let mut e = env(); e.globals.push((GlobalType { val_type: ValType::I32, mutable: false, shared: false }, ConstExpr::extended([Instruction::I32Const(1), Instruction::I32Eqz]))); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("global init reads a mutable global", { let mut e = env(); e.globals.push((GlobalType { val_type: ValType::I32, mutable: false, shared: false }, ConstExpr::global_get(0))); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("global init reads a later global", { let mut e = env(); e.globals.insert(0, (GlobalType { val_type: ValType::I64, mutable: false, shared: false }, ConstExpr::global_get(2))); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("global init leaves two values", { let mut e = env(); e.globals.push((GlobalType { val_type: ValType::I32, mutable: false, shared: false }, ConstExpr::i32_const(1).with_i32_const(2))); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("valid: extended constant expressions", { let mut e = env(); e.imports.push(("g", EntityType::Global(GlobalType { val_type: ValType::I32, mutable: false, shared: false }))); e.globals.push((GlobalType { val_type: ValType::I32, mutable: false, shared: false }, ConstExpr::global_get(0).with_i32_const(4).with_i32_mul())); e.globals.push((GlobalType { val_type: ValType::FUNCREF, mutable: false, shared: false }, ConstExpr::ref_func(0))); e }.func(0, vec![], |s| { s.ref_func(0).drop().end(); }).finish());
    add("duplicate export", { let mut e = env(); e.exports.push(("f", ExportKind::Func, 0)); e.exports.push(("f", ExportKind::Memory, 0)); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("export of an unknown function", { let mut e = env(); e.exports.push(("f", ExportKind::Func, 3)); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("export of an unknown global", { let mut e = env(); e.exports.push(("g", ExportKind::Global, 3)); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("start function with parameters", { let mut e = env(); e.start = Some(0); e }.func(1, vec![], |s| { s.local_get(0).end(); }).finish());
    add("start function unknown", { let mut e = env(); e.start = Some(4); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("element of an unknown table", { let mut e = env(); e.elements.push(ElementSegment { mode: ElementMode::Active { table: Some(4), offset: leak(ConstExpr::i32_const(0)) }, elements: Elements::Functions(Cow::Owned(vec![0])) }); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("element of an unknown function", { let mut e = env(); e.elements.push(ElementSegment { mode: ElementMode::Active { table: None, offset: leak(ConstExpr::i32_const(0)) }, elements: Elements::Functions(Cow::Owned(vec![0, 6])) }); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("element type mismatch", { let mut e = env(); e.tables = vec![TableType { element_type: er, table64: false, minimum: 1, maximum: None, shared: false }]; e.elements.push(ElementSegment { mode: ElementMode::Active { table: None, offset: leak(ConstExpr::i32_const(0)) }, elements: Elements::Functions(Cow::Owned(vec![0])) }); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("element offset of the wrong type", { let mut e = env(); e.elements.push(ElementSegment { mode: ElementMode::Active { table: None, offset: leak(ConstExpr::i64_const(0)) }, elements: Elements::Functions(Cow::Owned(vec![0])) }); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("element expression of the wrong type", { let mut e = env(); e.elements.push(ElementSegment { mode: ElementMode::Passive, elements: Elements::Expressions(fr, Cow::Owned(vec![ConstExpr::ref_null(HeapType::EXTERN)])) }); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("data of an unknown memory", { let mut e = env(); e.data.push((Some((2, ConstExpr::i32_const(0))), vec![1])); e.data_count = Some(2); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("data offset of the wrong type", { let mut e = env(); e.data.push((Some((0, ConstExpr::i64_const(0))), vec![1])); e.data_count = Some(2); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("function of an unknown type", env().func(8, vec![], |s| { s.end(); }).finish());
    add("import of an unknown type", { let mut e = env(); e.imports.push(("f", EntityType::Function(5))); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("memory minimum above maximum", { let mut e = env(); e.memories = vec![MemoryType { minimum: 3, maximum: Some(2), memory64: false, shared: false, page_size_log2: None }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("memory too large", { let mut e = env(); e.memories = vec![MemoryType { minimum: 65537, maximum: None, memory64: false, shared: false, page_size_log2: None }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("memory64 too large", { let mut e = env(); e.memories = vec![MemoryType { minimum: 1 << 49, maximum: None, memory64: true, shared: false, page_size_log2: None }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("shared memory without a maximum", { let mut e = env(); e.memories = vec![MemoryType { minimum: 1, maximum: None, memory64: false, shared: true, page_size_log2: None }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("custom page size", { let mut e = env(); e.memories = vec![MemoryType { minimum: 1, maximum: None, memory64: false, shared: false, page_size_log2: Some(0) }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("table minimum above maximum", { let mut e = env(); e.tables = vec![TableType { element_type: fr, table64: false, minimum: 3, maximum: Some(1), shared: false }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("table of a non-nullable type without an initializer", { let mut e = env(); e.tables = vec![TableType { element_type: non_null_func, table64: false, minimum: 1, maximum: None, shared: false }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("shared table", { let mut e = env(); e.tables = vec![TableType { element_type: fr, table64: false, minimum: 1, maximum: Some(1), shared: true }]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("shared global", { let mut e = env(); e.globals.push((GlobalType { val_type: ValType::I32, mutable: false, shared: true }, ConstExpr::i32_const(0))); e }.func(0, vec![], |s| { s.end(); }).finish());
    add("too many memories", { let mut e = env(); e.memories = vec![MemoryType { minimum: 0, maximum: None, memory64: false, shared: false, page_size_log2: None }; 101]; e }.func(0, vec![], |s| { s.end(); }).finish());
    add("valid: imports of every kind and a 64-bit table", { let mut e = env(); e.imports.push(("f", EntityType::Function(1))); e.imports.push(("t", EntityType::Table(TableType { element_type: er, table64: true, minimum: 0, maximum: Some(4), shared: false }))); e.imports.push(("m", EntityType::Memory(MemoryType { minimum: 0, maximum: Some(2), memory64: false, shared: true, page_size_log2: None }))); e.imports.push(("g", EntityType::Global(GlobalType { val_type: ValType::F32, mutable: true, shared: false }))); e.exports.push(("t", ExportKind::Table, 0)); e.exports.push(("g", ExportKind::Global, 0)); e.start = Some(1); e }.func(0, vec![], |s| { s.i32_const(1).call(0).drop().i64_const(0).table_size(0).i64_add().drop().end(); }).finish());
    v
}

fn main() {
    let mut s = String::new();
    s.push_str("// Generated by gen/fixtures with wasm-encoder 0.261.0: the bytes wasm-encoder writes for\n");
    s.push_str("// each case of encoder_tests.blood. Do not edit; regenerate.\nnamespace bwasm\n");
    for (name, bytes) in cases() {
        let ok = wasmparser::validate(&bytes);
        s.push_str(&format!("\n/// `{name}`: {} bytes{}.\npriv fn fixture_{name}() -> str {{\n", bytes.len(), if ok.is_ok() { ", valid" } else { "" }));
        let h = hex(&bytes);
        let chunks: Vec<&str> = h.as_bytes().chunks(96).map(|c| std::str::from_utf8(c).unwrap()).collect();
        if chunks.len() <= 1 {
            s.push_str(&format!("    \"{h}\"\n}}\n"));
        } else {
            s.push_str("    let s = \"\"\n");
            for c in chunks { s.push_str(&format!("    s.push(\"{c}\")\n")); }
            s.push_str("    s\n}\n");
        }
        eprintln!("{name}: {} bytes, valid: {:?}", bytes.len(), ok.err().map(|e| e.to_string()));
    }
    let comp = component();
    eprintln!("component: {} bytes, valid: {:?}", comp.len(), wasmparser::validate(&comp).err().map(|e| e.to_string()));
    s.push_str(&format!("\n/// A component with a custom section, the `program` module and a nested component.\npriv fn fixture_component() -> str {{\n    let s = \"\"\n"));
    for c in hex(&comp).as_bytes().chunks(96) { s.push_str(&format!("    s.push(\"{}\")\n", std::str::from_utf8(c).unwrap())); }
    s.push_str("    s\n}\n");
    s.push_str("\n/// Binaries the parser rejects: name, hex, and the error `wasmparser` reports.\npriv fn parse_error_cases() -> Vec<(str, str, str)> {\n    [\n");
    for (name, bytes) in parse_errors() {
        let mut v = wasmparser::Validator::new();
        let e = v.validate_all(&bytes).err().map(|e| e.to_string()).unwrap_or_else(|| "VALID".into());
        eprintln!("{name}: {e}");
        s.push_str(&format!("        (\"{name}\", \"{}\", {:?}),\n", hex(&bytes), e));
    }
    s.push_str("    ]\n}\n");
    s.push_str("\n/// Modules for the validator: name, hex, and what `wasmparser::validate` says (`VALID` or the\n/// error).\npriv fn validation_cases() -> Vec<(str, str, str)> {\n    [\n");
    for (name, bytes) in validation_cases() {
        let e = wasmparser::validate(&bytes).err().map(|e| e.to_string()).unwrap_or_else(|| "VALID".into());
        eprintln!("{name}: {e}");
        s.push_str(&format!("        (\"{name}\", \"{}\", {:?}),\n", hex(&bytes), e));
    }
    s.push_str("    ]\n}\n");
    print!("{s}");
}
