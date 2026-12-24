//! Writes the committed fixtures of `bloody/pkg/bwit_parser` and `bloody/pkg/bwit_component`.

use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::Path;

pub fn sha256(bytes: &[u8]) -> String {
    let mut s = String::new();
    for b in Sha256::digest(bytes) {
        write!(s, "{b:02x}").unwrap();
    }
    s
}

pub fn write(root: &Path, bloody: &Path) {
    parser(bloody, &bloody.join("pkg/bwit_parser/testdata"));
    component(root, &bloody.join("pkg/bwit_component/testdata"));
}

/// The `Bindgen` resolve `ComponentEncoder::module` works on: the metadata decoded and merged
/// twice into a default `Bindgen` (once in `metadata::decode`, once in `merge_metadata`).
pub fn merged(core: &[u8], bits: usize) -> (wit_parser::Resolve, wit_parser::WorldId) {
    let (_, bindgen) = wit_component::metadata::decode(&crate::embed(core, bits)).unwrap();
    let mut b = wit_component::metadata::Bindgen::default();
    b.merge(bindgen).unwrap();
    (b.resolve, b.world)
}

/// `bwit_component/testdata`: per combination the metadata section, the decoded and merged
/// resolve, and the component of a minimized core module (as SHA-256 and length), the minimized
/// cores themselves, and full bytes for a few combinations.
fn component(root: &Path, out: &Path) {
    std::fs::create_dir_all(out.join("cores")).unwrap();
    let mut metadata = String::new();
    let mut decoded = String::new();
    let mut merged_t = String::new();
    let mut components = String::new();
    for bits in 0..64usize {
        let real = std::fs::read(root.join(format!("cores/p{bits:02}.wasm"))).unwrap();
        let oracle = std::fs::read(root.join(format!("cores/p{bits:02}.component.wasm"))).unwrap();
        let raw = crate::minimize::raw(&real);
        assert!(crate::wrap(&raw, bits).unwrap() == oracle, "p{bits:02}: raw core");
        let min = crate::minimize::minimize(&raw);
        std::fs::write(out.join(format!("cores/p{bits:02}.wasm")), &min).unwrap();

        let (r, w) = crate::resolve(bits);
        let enc = wit_component::metadata::encode(&r, w, wit_component::StringEncoding::UTF8, None, true).unwrap();
        writeln!(metadata, "{bits} {} {}", enc.len(), sha256(&enc)).unwrap();
        let (dr, dw) = wit_parser::decoding::decode_world(&enc).unwrap();
        let djson = crate::dump::json(&dr);
        writeln!(decoded, "{bits} {} {}", dw.index(), sha256(djson.as_bytes())).unwrap();
        let (mr, mw) = merged(&min, bits);
        let mjson = crate::dump::json(&mr);
        writeln!(merged_t, "{bits} {} {}", mw.index(), sha256(mjson.as_bytes())).unwrap();
        let c = crate::wrap(&min, bits).unwrap();
        writeln!(components, "{bits} {} {}", c.len(), sha256(&c)).unwrap();
        if bits == 0 || bits == 63 {
            std::fs::write(out.join(format!("metadata-{bits:02}.bin")), &enc).unwrap();
            std::fs::write(out.join(format!("decoded-{bits:02}.json")), &djson).unwrap();
            std::fs::write(out.join(format!("merged-{bits:02}.json")), &mjson).unwrap();
            std::fs::write(out.join(format!("component-{bits:02}.wasm")), &c).unwrap();
        }
        if bits == 0 {
            std::fs::write(out.join("real-p00.wasm"), &raw).unwrap();
            writeln!(components, "real0 {} {}", oracle.len(), sha256(&oracle)).unwrap();
        }
    }
    std::fs::write(out.join("metadata.txt"), metadata).unwrap();
    std::fs::write(out.join("decoded.txt"), decoded).unwrap();
    std::fs::write(out.join("merged.txt"), merged_t).unwrap();
    std::fs::write(out.join("components.txt"), components).unwrap();
}

/// `bwit_parser/testdata`: the vendored WIT, the JSON of the `Resolve` of the largest
/// combination, and for every combination the selected world and the SHA-256 of its JSON.
fn parser(bloody: &Path, out: &Path) {
    let wit = bloody.join("../crates/emela-codegen-wasm/wit");
    std::fs::create_dir_all(out.join("wit/deps")).unwrap();
    for f in [
        "emela.wit",
        "service.wit",
        "LICENSE",
        "deps/random.wit",
        "deps/clocks.wit",
        "deps/sockets.wit",
        "deps/filesystem.wit",
        "deps/cli.wit",
        "deps/http.wit",
    ] {
        std::fs::copy(wit.join(f), out.join("wit").join(f)).unwrap();
    }
    let mut table = String::new();
    for bits in 0..64 {
        let (r, w) = crate::resolve(bits);
        let json = crate::dump::json(&r);
        if bits == 63 {
            std::fs::write(out.join("resolve-63.json"), &json).unwrap();
        }
        writeln!(table, "{bits} {} {}", w.index(), sha256(json.as_bytes())).unwrap();
    }
    std::fs::write(out.join("resolve.txt"), table).unwrap();
}
