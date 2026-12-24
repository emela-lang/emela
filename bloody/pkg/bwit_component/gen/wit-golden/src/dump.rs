//! The JSON `wit-parser`'s `serde` feature writes for a `Resolve`.

use wit_parser::Resolve;

pub fn json(resolve: &Resolve) -> String {
    serde_json::to_string_pretty(resolve).unwrap()
}
