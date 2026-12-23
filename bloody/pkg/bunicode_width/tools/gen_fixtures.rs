use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use std::fmt::Write;

struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let mut out = String::new();
    if mode == "chars" {
        // Runs of equal char width: "start width" with 9 for None.
        let mut last = 100u8;
        for cp in 0..=0x10FFFFu32 {
            let Some(c) = char::from_u32(cp) else { continue };
            let w = c.width().map_or(9, |w| w as u8);
            if w != last {
                writeln!(out, "{cp:X} {w}").unwrap();
                last = w;
            }
        }
    } else {
        let mut strs: Vec<String> = Vec::new();
        let emoji = std::fs::read_to_string(std::env::args().nth(2).unwrap()).unwrap();
        for line in emoji.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let Some((cps, _)) = line.split_once(';') else { continue };
            let s: String = cps.split_whitespace().map(|h| char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap()).collect();
            strs.push(s);
        }
        let fixed = ["", "a", "\t", "\r\n", "a\rb", "\n\r", "\u{0}", "\u{7f}\u{9f}\u{a0}", "é", "e\u{301}", "宽字",
            "\u{644}\u{622}", "\u{622}\u{644}", "\u{5d0}\u{200d}\u{5dc}", "\u{1780}\u{17d2}\u{1781}", "\u{1a10}\u{200d}\u{1a17}\u{1a15}",
            "\u{2d31}\u{2d7f}\u{2d32}", "\u{a4fc}\u{a4f8}", "\u{10c03}\u{200d}\u{10c32}", "\u{16d67}\u{16d63}", "\u{16d67}\u{16d67}", "\u{16d67}\u{16d68}",
            "\u{2018}\u{fe01}", "\u{2764}\u{fe0f}", "\u{2764}\u{fe0e}", "\u{231a}\u{fe0e}", "\u{1f1ef}\u{1f1f5}", "\u{1f1ef}\u{1f1f5}\u{1f1fa}",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}", "\u{1f44d}\u{1f3fd}", "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "#\u{fe0f}\u{20e3}", "\u{1f1e6}\u{200d}\u{1f1e7}\u{1f1e8}", "\u{17d8}", "\u{1160}\u{11a8}", "\u{ad}", "\u{200b}\u{2060}"];
        for f in fixed { strs.push(f.to_string()); }
        // Random strings over characters that take part in the sequence rules.
        let pool: Vec<char> = [
            'a', '0', '#', '*', '\n', '\r', '\t', '\u{a0}', '\u{301}', '\u{34f}', '\u{5d0}', '\u{5dc}', '\u{622}', '\u{644}', '\u{6b5}', '\u{670}',
            '\u{1780}', '\u{17d2}', '\u{17b4}', '\u{180b}', '\u{1a10}', '\u{1a15}', '\u{1a17}', '\u{200d}', '\u{2018}', '\u{201d}', '\u{20e3}',
            '\u{231a}', '\u{2764}', '\u{2d31}', '\u{2d7f}', '\u{2d6f}', '\u{a4fc}', '\u{a4f8}', '\u{fe01}', '\u{fe0e}', '\u{fe0f}', '\u{10c03}',
            '\u{10c32}', '\u{16d63}', '\u{16d67}', '\u{16d68}', '\u{16d69}', '\u{1f1e6}', '\u{1f1ff}', '\u{1f3f4}', '\u{1f3fb}', '\u{1f44d}',
            '\u{1f468}', '\u{1f600}', '\u{e0030}', '\u{e0061}', '\u{e007f}', '\u{e0100}', '\u{4e00}', '\u{ff01}', '\u{0}', '\u{7f}',
        ].to_vec();
        let mut r = Lcg(7);
        for _ in 0..4000 {
            let n = 1 + r.next(7);
            let s: String = (0..n).map(|_| pool[r.next(pool.len() as u64) as usize]).collect();
            strs.push(s);
        }
        for s in &strs {
            let cps: Vec<String> = s.chars().map(|c| format!("{:X}", c as u32)).collect();
            writeln!(out, "{} {}", s.width(), cps.join(" ")).unwrap();
        }
    }
    print!("{out}");
}
