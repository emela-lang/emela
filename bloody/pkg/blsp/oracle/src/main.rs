#![allow(deprecated)]
use lsp_types::*;
use serde::Serialize;
use std::str::FromStr;

fn out<T: Serialize + serde::de::DeserializeOwned>(name: &str, v: &T) {
    let text = serde_json::to_string(v).unwrap();
    println!("{name}\t{text}");
    let back: T = serde_json::from_str(&text).unwrap();
    let re = serde_json::to_string(&back).unwrap();
    if re != text {
        println!("{name}_re\t{re}");
    }
}
fn uri(s: &str) -> Uri { Uri::from_str(s).unwrap() }
fn pos(l: u32, c: u32) -> Position { Position::new(l, c) }
fn rng(a: u32, b: u32, c: u32, d: u32) -> Range { Range::new(pos(a, b), pos(c, d)) }

mod basic;
mod diag;
mod edit;
mod sync;
mod window;
mod caps;
mod lifecycle;
mod nav;
mod editing;
mod semantic;
mod messages;
mod params;
fn main() {
    let which = std::env::args().nth(1).unwrap_or_default();
    match which.as_str() {
        "basic" => basic::run(),
        "diag" => diag::run(),
        "edit" => edit::run(),
        "sync" => sync::run(),
        "window" => window::run(),
        "caps" => caps::run(),
        "lifecycle" => lifecycle::run(),
        "nav" => nav::run(),
        "editing" => editing::run(),
        "semantic" => semantic::run(),
        "messages" => messages::run(),
        "params-stdin" => params::stdin(),
        "escapes" => params::escapes(),
        "bodies-stdin" => params::bodies(),
        "streams-stdin" => params::streams(),
        _ => panic!("which"),
    }
}
