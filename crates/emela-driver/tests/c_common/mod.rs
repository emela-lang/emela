//! Shared cache of precompiled `emela_runtime.o` objects for the native tests of `emela-driver`.
//!
//! `targets/c.rs` (its existing tests) and `targets/profile.rs` intentionally do not use this
//! cache, so that the single-invocation build path required by `[target.native.cc]` and profiling
//! builds (`-g -fno-omit-frame-pointer`) remain covered directly.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use emela_codegen_c::{EMELA_H, RUNTIME_C, RUNTIME_H};
use emela_driver::{CC_FLAGS, CoreC, compile_runtime_object};

/// Deterministic key for a cached `emela_runtime.o`, shared across nextest processes.
#[allow(clippy::too_many_arguments)]
pub fn cache_key(
    cc: &Path,
    version_stdout: &[u8],
    version_stderr: &[u8],
    cc_flags: &[&str],
    flags: &[String],
    runtime_c: &str,
    runtime_h: &str,
    emela_h: &str,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    cc.hash(&mut hasher);
    version_stdout.hash(&mut hasher);
    version_stderr.hash(&mut hasher);
    cc_flags.hash(&mut hasher);
    flags.hash(&mut hasher);
    runtime_c.hash(&mut hasher);
    runtime_h.hash(&mut hasher);
    emela_h.hash(&mut hasher);
    hasher.finish()
}

/// Returns the cached `emela_runtime.o` for `cc` and `flags` under `cache_dir`, compiling it once
/// into a unique staging directory and atomically renaming it into place if missing.
pub fn cached_runtime_object_in(cc: &Path, flags: &[String], cache_dir: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);

    let version_out = Command::new(cc)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|err| panic!("cannot start `{}`: {err}", cc.display()));
    assert!(
        version_out.status.success(),
        "`{}` --version failed:\n{}",
        cc.display(),
        String::from_utf8_lossy(&version_out.stderr)
    );

    let hash = cache_key(
        cc,
        &version_out.stdout,
        &version_out.stderr,
        &CC_FLAGS,
        flags,
        RUNTIME_C,
        RUNTIME_H,
        EMELA_H,
    );
    let object = cache_dir.join(format!("runtime-{hash:016x}.o"));
    if object.is_file() {
        return object;
    }

    std::fs::create_dir_all(cache_dir).unwrap();
    let id = format!(
        "{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let stage = cache_dir.join(format!("stage-{id}"));
    std::fs::create_dir_all(&stage).unwrap();
    let compiled = compile_runtime_object(cc, flags, &stage, Path::new("runtime.o"));
    if let Err(d) = compiled {
        let _ = std::fs::remove_dir_all(&stage);
        panic!("failed to compile cached runtime object: {d:?}");
    }
    let renamed = std::fs::rename(stage.join("runtime.o"), &object);
    let _ = std::fs::remove_dir_all(&stage);
    if let Err(err) = renamed {
        assert!(
            object.is_file(),
            "failed to install cached runtime object {}: {err}",
            object.display()
        );
    }
    object
}

/// Builds a [`CoreC`] configured with `cc`, `flags`, and a process-shared cached `emela_runtime.o`
/// under `CARGO_TARGET_TMPDIR`.
pub fn with_cached_runtime(cc: &Path, flags: &[&str]) -> CoreC {
    let owned: Vec<String> = flags.iter().map(|f| (*f).to_owned()).collect();
    let cache_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("driver-runtime-cache");
    let object = cached_runtime_object_in(cc, &owned, &cache_dir);
    CoreC::with_cc(cc, flags).with_runtime_object(object)
}
