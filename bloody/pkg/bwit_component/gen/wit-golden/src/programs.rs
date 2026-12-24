//! The 64 Emela programs, one per combination of `OptionalImports`, built with the oracle.

use std::path::{Path, PathBuf};
use std::process::Command;

fn oracle() -> String {
    std::env::var("EMELA_ORACLE").unwrap_or_else(|_| {
        format!("{}/.cache/bloody-emela/emela-oracle-cc709495", std::env::var("HOME").unwrap())
    })
}

pub fn source(bits: usize) -> String {
    let env = bits & 1 != 0;
    let random = bits & 2 != 0;
    let clock = bits & 4 != 0;
    let mono = bits & 8 != 0;
    let fs = bits & 16 != 0;
    let service = bits & 32 != 0;
    let mut s = String::new();
    if env {
        s.push_str("import Std.Env.{Env, SystemEnv}\n");
    }
    if random {
        s.push_str("import Std.Random.{Random, SystemRandom}\n");
    }
    if clock || mono {
        s.push_str("import Std.Clock.{Clock, SystemClock}\n");
    }
    if clock {
        s.push_str("import Std.Instant.{Instant}\n");
    }
    if fs {
        s.push_str("import Std.FileSystem.{FileSystem, SystemFileSystem}\n");
    }
    if service {
        s.push_str("import Std.Http\nimport Std.Http.Request.{Request}\nimport Std.Http.Response.{Response}\n");
    }
    s.push('\n');
    let mut body = String::new();
    if env {
        body.push_str("  with SystemEnv {\n    dbg((use Env).get(\"X\"))\n  }\n");
    }
    if random {
        body.push_str("  with SystemRandom {\n    dbg((use Random).int())\n  }\n");
    }
    if clock {
        body.push_str(
            "  with SystemClock {\n    dbg(Instant.to_unix_milliseconds((use Clock).now()) > 0)\n  }\n",
        );
    }
    if mono {
        body.push_str("  with SystemClock {\n    (use Clock).sleep(0)\n  }\n");
    }
    if fs {
        if service {
            body.push_str(
                "  with SystemFileSystem {\n    fs = use FileSystem\n    {\n      fs.write_text(\"x.txt\", \"x\")\n    } escape {\n      _ -> ()\n    }\n  }\n",
            );
        } else {
            body.push_str(
                "  with SystemFileSystem {\n    fs = use FileSystem\n    fs.write_text(\"x.txt\", \"x\")\n  }\n",
            );
        }
    }
    if service {
        s.push_str("@entry(Http.serve)\npub fn app(request: Request) -> Response {\n");
        s.push_str(&body);
        s.push_str("  Response.new(200, request.url)\n}\n");
    } else {
        s.push_str("fn main() {\n");
        s.push_str(&body);
        if body.is_empty() {
            s.push_str("  dbg(1)\n");
        }
        s.push_str("}\n");
    }
    s
}

/// Builds the program of `bits` with the oracle and returns the component.
pub fn build(root: &Path, bits: usize) -> Vec<u8> {
    let dir: PathBuf = root.join(format!("programs/p{bits:02}"));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Pome.toml"), "").unwrap();
    std::fs::write(dir.join("src/main.emel"), source(bits)).unwrap();
    let out = Command::new(oracle())
        .args(["build", "--target", "wasm", "."])
        .current_dir(&dir)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "p{bits:02}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read(dir.join("target/emela/wasm/main.wasm")).unwrap()
}
