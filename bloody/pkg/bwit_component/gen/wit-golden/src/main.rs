//! Golden data for `bloody/pkg/bwit_parser` and `bloody/pkg/bwit_component`.
//!
//! `cargo gc run --release -- programs` builds the 64 programs with the oracle and keeps their
//! core modules in the work directory; `cargo gc run --release -- fixtures <bloody dir>` writes
//! the fixtures of both packages. The work directory is `$WIT_GOLDEN_WORK`, by default
//! `~/.cache/bloody-emela/wit-golden`; the oracle is `$EMELA_ORACLE`, by default
//! `~/.cache/bloody-emela/emela-oracle-cc709495`. The WIT is read from `bwit_parser/testdata/wit`
//! (a copy of `crates/emela-codegen-wasm/wit` at commit `cc709495`).

mod dump;
mod fixtures;
mod minimize;
mod programs;

use std::path::Path;

use wit_component::{ComponentEncoder, StringEncoding, embed_component_metadata};
use wit_parser::Resolve;

pub const RANDOM: &str = include_str!("../../../../bwit_parser/testdata/wit/deps/random.wit");
pub const CLOCKS: &str = include_str!("../../../../bwit_parser/testdata/wit/deps/clocks.wit");
pub const SOCKETS: &str = include_str!("../../../../bwit_parser/testdata/wit/deps/sockets.wit");
pub const FILESYSTEM: &str = include_str!("../../../../bwit_parser/testdata/wit/deps/filesystem.wit");
pub const CLI: &str = include_str!("../../../../bwit_parser/testdata/wit/deps/cli.wit");
pub const HTTP: &str = include_str!("../../../../bwit_parser/testdata/wit/deps/http.wit");
pub const WORLD: &str = include_str!("../../../../bwit_parser/testdata/wit/emela.wit");
pub const SERVICE_WORLD: &str = include_str!("../../../../bwit_parser/testdata/wit/service.wit");

pub const DEPS: [(&str, &str); 6] = [
    ("deps/random.wit", RANDOM),
    ("deps/clocks.wit", CLOCKS),
    ("deps/sockets.wit", SOCKETS),
    ("deps/filesystem.wit", FILESYSTEM),
    ("deps/cli.wit", CLI),
    ("deps/http.wit", HTTP),
];

const OPTIONAL_MARKER: &str = "  // @optional-imports";

/// `component.rs`'s `world_source`, with the combination as its bits.
pub fn world_source(bits: usize) -> String {
    let service = bits & 32 != 0;
    let world = if service { SERVICE_WORLD } else { WORLD };
    let (before, after) = world.split_once(OPTIONAL_MARKER).unwrap();
    let mut imports = String::new();
    if bits & 1 != 0 {
        imports.push_str("  import wasi:cli/environment@0.3.0;\n");
    }
    if bits & 2 != 0 {
        imports.push_str("  import wasi:random/random@0.3.0;\n");
    }
    if bits & 4 != 0 {
        imports.push_str("  import wasi:clocks/system-clock@0.3.0;\n");
    }
    if bits & 8 != 0 {
        imports.push_str("  import wasi:clocks/monotonic-clock@0.3.0;\n");
    }
    if bits & 16 != 0 {
        imports.push_str("  import wasi:filesystem/types@0.3.0;\n");
        imports.push_str("  import wasi:filesystem/preopens@0.3.0;\n");
    }
    format!("{before}{}{after}", imports.trim_end())
}

pub fn resolve(bits: usize) -> (Resolve, wit_parser::WorldId) {
    let mut resolve = Resolve::default();
    for (path, source) in DEPS {
        resolve.push_str(path, source).unwrap();
    }
    let pkg = resolve.push_str("emela.wit", &world_source(bits)).unwrap();
    let name = if bits & 32 != 0 { "service" } else { "emela" };
    let world = resolve.select_world(&[pkg], Some(name)).unwrap();
    (resolve, world)
}

pub fn embed(core: &[u8], bits: usize) -> Vec<u8> {
    let (resolve, world) = resolve(bits);
    let mut core = core.to_vec();
    embed_component_metadata(&mut core, &resolve, world, StringEncoding::UTF8, true).unwrap();
    core
}

/// `component.rs`'s `wrap`.
pub fn wrap(core: &[u8], bits: usize) -> Result<Vec<u8>, String> {
    let core = embed(core, bits);
    let mut encoder = ComponentEncoder::default();
    encoder
        .module(&core)
        .map_err(|e| format!("the core module does not match the command world: {e}"))?
        .validate(true);
    encoder
        .encode()
        .map_err(|e| format!("cannot encode the component: {e:#}"))
}

/// The first core module of a component: the main module `wit-component` embeds verbatim.
pub fn main_module(component: &[u8]) -> Vec<u8> {
    for payload in wasmparser::Parser::new(0).parse_all(component) {
        if let wasmparser::Payload::ModuleSection {
            unchecked_range, ..
        } = payload.unwrap()
        {
            return component[unchecked_range.start as usize..unchecked_range.end as usize].to_vec();
        }
    }
    panic!("no core module")
}

/// The bits the core module's imports imply.
pub fn bits_of(core: &[u8], service: bool) -> usize {
    let mut bits = if service { 32 } else { 0 };
    for payload in wasmparser::Parser::new(0).parse_all(core) {
        if let wasmparser::Payload::ImportSection(s) = payload.unwrap() {
            for i in s.into_imports() {
                match i.unwrap().module {
                    "wasi:cli/environment@0.3.0" => bits |= 1,
                    "wasi:random/random@0.3.0" => bits |= 2,
                    "wasi:clocks/system-clock@0.3.0" => bits |= 4,
                    "wasi:clocks/monotonic-clock@0.3.0" => bits |= 8,
                    "wasi:filesystem/types@0.3.0" => bits |= 16,
                    _ => {}
                }
            }
        }
    }
    bits
}

fn main() {
    let work = std::env::var("WIT_GOLDEN_WORK").unwrap_or_else(|_| {
        format!("{}/.cache/bloody-emela/wit-golden", std::env::var("HOME").unwrap())
    });
    let root = Path::new(&work);
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("programs") => {
            std::fs::create_dir_all(root.join("cores")).unwrap();
            for bits in 0..64 {
                let component = programs::build(root, bits);
                let core = main_module(&component);
                assert_eq!(
                    bits_of(&core, bits & 32 != 0),
                    bits,
                    "p{bits:02} does not import what it should"
                );
                let again = wrap(&core, bits).unwrap();
                assert!(again == component, "p{bits:02}: wrap(core) differs from the oracle");
                std::fs::write(root.join(format!("cores/p{bits:02}.wasm")), &core).unwrap();
                std::fs::write(root.join(format!("cores/p{bits:02}.component.wasm")), &component)
                    .unwrap();
                eprintln!("p{bits:02}: core {} component {}", core.len(), component.len());
            }
        }
        Some("print") => {
            let bytes = std::fs::read(&args[2]).unwrap();
            println!("{}", wasmprinter::print_bytes(&bytes).unwrap());
        }
        Some("json") => {
            let bits: usize = args[2].parse().unwrap();
            let (r, w) = resolve(bits);
            println!("{}", dump::json(&r));
            eprintln!("world {}", w.index());
        }
        Some("names") => {
            let mut all = std::collections::BTreeSet::new();
            for bits in 0..64 {
                let core = std::fs::read(root.join(format!("cores/p{bits:02}.wasm"))).unwrap();
                for l in list_imports_exports(&core) {
                    let l = l.split(" TypeRef").next().unwrap().to_string();
                    all.insert(l);
                }
            }
            for l in all { println!("{l}"); }
        }
        Some("merged") => {
            let bits: usize = args[2].parse().unwrap();
            let core = std::fs::read(root.join(format!("cores/p{bits:02}.wasm"))).unwrap();
            let (_, bindgen) = wit_component::metadata::decode(&embed(&core, bits)).unwrap();
            let mut b = wit_component::metadata::Bindgen::default();
            b.merge(bindgen).unwrap();
            println!("{}", dump::json(&b.resolve));
            eprintln!("world {}", b.world.index());
        }
        Some("sizes") => {
            for bits in [0usize, 31, 32, 63] {
                let (r, w) = resolve(bits);
                let enc = wit_component::metadata::encode(&r, w, StringEncoding::UTF8, None, true).unwrap();
                let (dr, dw) = wit_parser::decoding::decode_world(&enc).unwrap();
                let core = std::fs::read(root.join(format!("cores/p{bits:02}.wasm"))).unwrap();
                let (_, bindgen) = wit_component::metadata::decode(&embed(&core, bits)).unwrap();
                let mut b = wit_component::metadata::Bindgen::default();
                b.merge(bindgen).unwrap();
                eprintln!("{bits}: metadata {} decoded-json {} (world {}) merged-json {}", enc.len(), dump::json(&dr).len(), dw.index(), dump::json(&b.resolve).len());
            }
        }
        Some("fixtures") => fixtures::write(root, Path::new(&args[2])),
        _ => eprintln!("usage: wit-golden programs | print FILE | fixtures BLOODY_DIR"),
    }
}

#[allow(dead_code)]
pub fn list_imports_exports(core: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(core) {
        match payload.unwrap() {
            wasmparser::Payload::ImportSection(s) => {
                for i in s.into_imports() {
                    let i = i.unwrap();
                    out.push(format!("import {} {} {:?}", i.module, i.name, i.ty));
                }
            }
            wasmparser::Payload::ExportSection(s) => {
                for e in s {
                    let e = e.unwrap();
                    out.push(format!("export {} {:?}", e.name, e.kind));
                }
            }
            _ => {}
        }
    }
    out
}
