//! Core modules for the fixtures: the real ones without the `producers` section `wit-component`
//! added, and minimized ones that keep only what `wit-component` reads (types, imports, memory,
//! exports and the exported functions, with `unreachable` bodies).

use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction, Module,
    RawSection,
};
use wasmparser::{ExternalKind, Parser, Payload, TypeRef};

/// The core module as the emitter wrote it: without the trailing `producers` section.
pub fn raw(core: &[u8]) -> Vec<u8> {
    let mut m = Module::new();
    for payload in Parser::new(0).parse_all(core) {
        let payload = payload.unwrap();
        if let Payload::CustomSection(c) = &payload {
            if c.name() == "producers" {
                continue;
            }
        }
        if let Some((id, range)) = payload.as_section() {
            m.section(&RawSection { id, data: &core[range.start as usize..range.end as usize] });
        }
    }
    m.finish()
}

pub fn minimize(core: &[u8]) -> Vec<u8> {
    let mut types_raw = None;
    let mut imports_raw = None;
    let mut memory_raw = None;
    let mut imported_funcs = 0u32;
    let mut func_types: Vec<u32> = Vec::new();
    let mut exports = Vec::new();
    for payload in Parser::new(0).parse_all(core) {
        let payload = payload.unwrap();
        match &payload {
            Payload::TypeSection(s) => types_raw = Some(s.range()),
            Payload::ImportSection(s) => {
                imports_raw = Some(s.range());
                for i in s.clone().into_imports() {
                    if let TypeRef::Func(_) = i.unwrap().ty {
                        imported_funcs += 1;
                    }
                }
            }
            Payload::FunctionSection(s) => {
                for t in s.clone() {
                    func_types.push(t.unwrap());
                }
            }
            Payload::MemorySection(s) => memory_raw = Some(s.range()),
            Payload::ExportSection(s) => {
                for e in s.clone() {
                    let e = e.unwrap();
                    exports.push((e.name.to_string(), e.kind, e.index));
                }
            }
            _ => {}
        }
    }
    let mut m = Module::new();
    let raw = |r: std::ops::Range<usize>| &core[r];
    let tr = types_raw.unwrap();
    m.section(&RawSection { id: 1, data: raw(tr.start as usize..tr.end as usize) });
    let ir = imports_raw.unwrap();
    m.section(&RawSection { id: 2, data: raw(ir.start as usize..ir.end as usize) });
    let mut funcs = FunctionSection::new();
    let mut code = CodeSection::new();
    let mut new_exports = ExportSection::new();
    let mut kept = 0u32;
    let mut out_exports = Vec::new();
    for (name, kind, index) in &exports {
        match kind {
            ExternalKind::Func => {
                let ty = func_types[(*index - imported_funcs) as usize];
                funcs.function(ty);
                let mut f = Function::new([]);
                f.instruction(&Instruction::Unreachable);
                f.instruction(&Instruction::End);
                code.function(&f);
                out_exports.push((name.clone(), ExportKind::Func, imported_funcs + kept));
                kept += 1;
            }
            ExternalKind::Memory => out_exports.push((name.clone(), ExportKind::Memory, *index)),
            k => panic!("unexpected export kind {k:?}"),
        }
    }
    for (name, kind, index) in &out_exports {
        new_exports.export(name, *kind, *index);
    }
    m.section(&funcs);
    let mr = memory_raw.unwrap();
    m.section(&RawSection { id: 5, data: raw(mr.start as usize..mr.end as usize) });
    m.section(&new_exports);
    m.section(&code);
    m.finish()
}
