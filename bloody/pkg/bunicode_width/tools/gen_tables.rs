#[allow(dead_code, unused)]
#[path = "../uwtables.rs"]
mod uwtables;
use uwtables::*;

fn ranges(f: impl Fn(char) -> bool) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for cp in 0..=0x10FFFFu32 {
        let Some(c) = char::from_u32(cp) else { continue };
        if f(c) {
            match out.last_mut() {
                Some(r) if r.1 + 1 == cp || (r.1 == 0xD7FF && cp == 0xE000) => r.1 = cp,
                _ => out.push((cp, cp)),
            }
        }
    }
    out
}

fn emit_ranges(name: &str, doc: &str, rs: &[(u32, u32)]) -> String {
    let mut s = format!("/// {doc}\nconst {name}_LO: [u32; {}] = [\n", rs.len());
    for chunk in rs.chunks(8) {
        s += "    ";
        s += &chunk.iter().map(|r| format!("0x{:X}", r.0)).collect::<Vec<_>>().join(", ");
        s += ",\n";
    }
    s += &format!("]\n\n/// The last code point of each range in [[unicode_width.{name}_LO]].\nconst {name}_HI: [u32; {}] = [\n", rs.len());
    for chunk in rs.chunks(8) {
        s += "    ";
        s += &chunk.iter().map(|r| format!("0x{:X}", r.1)).collect::<Vec<_>>().join(", ");
        s += ",\n";
    }
    s += "]\n\n";
    s
}

fn main() {
    // Runs of the 2-bit trie value (3 means "look at the special cases").
    let mut starts: Vec<u32> = Vec::new();
    let mut vals: Vec<u8> = Vec::new();
    for cp in 0..=0x10FFFFu32 {
        let v = match char::from_u32(cp) {
            Some(c) => {
                let (w, info) = lookup_width(c);
                // Recover the raw trie value: a special case is anything with non-default info
                // or the U+17D8 case that returns width 3.
                if info.0 != 0 || w == 3 { 3 } else { w }
            }
            None => 1,
        };
        if vals.last() != Some(&v) {
            starts.push(cp);
            vals.push(v);
        }
    }
    let mut s = String::new();
    s += "/// Tables generated from the Rust crate `unicode-width` 0.2.2 (Unicode 17.0.0) by a program\n";
    s += "/// that calls its private table functions for every code point. Do not edit by hand.\n";
    s += "namespace unicode_width\n\n";
    s += &format!("/// The first code point of each run of equal width class. The class is 0, 1 or 2 columns, or\n/// 3 for a code point whose width depends on [[bunicode_width.special_case]].\nconst WIDTH_STARTS: [u32; {}] = [\n", starts.len());
    for chunk in starts.chunks(8) {
        s += "    ";
        s += &chunk.iter().map(|v| format!("0x{v:X}")).collect::<Vec<_>>().join(", ");
        s += ",\n";
    }
    s += &format!("]\n\n/// The width class of each run in [[bunicode_width.WIDTH_STARTS]].\nconst WIDTH_CLASSES: [u8; {}] = [\n", vals.len());
    for chunk in vals.chunks(32) {
        s += "    ";
        s += &chunk.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ");
        s += ",\n";
    }
    s += "]\n\n";
    // Zero-width code points that are not transparent: the complement within width 0.
    let ntz = ranges(|c| lookup_width(c).0 == 0 && !is_transparent_zero_width(c));
    s += &emit_ranges("NON_TRANSPARENT_ZERO_WIDTHS", "Zero-width code points that a joining Alef does not see through.", &ntz);
    s += &emit_ranges("EMOJI_PRESENTATION", "Code points that start an emoji presentation sequence (`starts_emoji_presentation_seq`).", &ranges(starts_emoji_presentation_seq));
    s += &emit_ranges("TEXT_PRESENTATION", "Code points that start a non-ideographic text presentation sequence.", &ranges(starts_non_ideographic_text_presentation_seq));
    s += &emit_ranges("EMOJI_MODIFIER_BASE", "Emoji modifier bases (`is_emoji_modifier_base`).", &ranges(is_emoji_modifier_base));
    print!("{s}");
    eprintln!("runs {} ntz {}", starts.len(), ntz.len());
}
