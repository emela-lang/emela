//! Compiles Emela sources to C, builds them with cc and runs them.
//!
//! Programs print with `print(s)`, a pure external function named `emela_test_print` (declared by
//! [`PRELUDE`], or in `tests/programs` with `./print.c`, which the driver compiles) that [`HELPER`]
//! implements here (lowering without source paths leaves the file unresolved); `dbg` writes to
//! stderr. Runs set `EMELA_LEAK_CHECK`, so a program
//! that leaves allocations live exits with 99 and says so on stderr.
//!
//! Builds use the flags of `[target.native.cc]` without `-O2`.

#![allow(dead_code)]

#[path = "../../../emela-core/tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use emela_codegen_c::{
    BUNDLED_DIR, CError, COutput, Entry, RUNTIME_C_FILE, RUNTIME_FILES, compile,
};
use emela_core::Roots;

/// The host side of `print`, of `sleep`, `never` and `refuse` (`tests/programs/sleep.c`, `never.c`
/// and `refuse.c`, each a `suspend fn`), and of the functions of `tests/programs/unsigned.c`.
pub const HELPER: &str = r#"#include <stdio.h>
#include <stdint.h>
#include "emela.h"
extern int64_t em_live;
void emela_test_print(const char *s) { puts(s); }
int64_t emela_test_live(void) { return em_live; }
uint8_t emela_test_half8(uint8_t n) { return n >> 1; }
uint32_t emela_test_half32(uint32_t n) { return n >> 1; }
uint64_t emela_test_half64(uint64_t n) { return n >> 1; }
uint8_t emela_test_odd8(uint8_t n) { return (uint8_t)(n * 2 + 1); }
uint32_t emela_test_odd32(uint32_t n) { return n * 2 + 1; }
uint64_t emela_test_odd64(uint64_t n) { return n * 2 + 1; }
void emela_test_later8(uint8_t n, em_task *task) { em_complete_uint8(task, n); }
void emela_test_later32(uint32_t n, em_task *task) { em_complete_uint(task, n); }
void emela_test_later64(uint64_t n, em_task *task) { em_complete_uint64(task, n); }
static void emela_test_wake(em_task *task, void *ctx) { em_complete_int(task, (int32_t)(intptr_t)ctx); }
void emela_test_sleep(int32_t ms, em_task *task) {
  em_after(ms, task, emela_test_wake, (void *)(intptr_t)ms);
  em_on_cancel(task, emela_test_wake, (void *)(intptr_t)ms);
}
void emela_test_never(em_task *task) { (void)task; }
static void emela_test_refused(em_task *task, void *ctx) {
  (void)ctx;
  puts("canceled");
  em_complete_defect(task, "refused");
}
void emela_test_refuse(em_task *task) {
  puts("started");
  em_on_cancel(task, emela_test_refused, NULL);
}
"#;

/// Declares `print` for the test programs.
pub const PRELUDE: &str = r#"@external(js, "console.log")
@external(c, "emela_test_print")
pure fn print(s: String) -> ()
"#;

/// Lowers `src` and compiles it to C.
pub fn to_c(src: &str) -> Result<COutput, Vec<CError>> {
    let m = support::try_lower(&[("main.emel", src)], Roots::Exported)
        .unwrap_or_else(|e| panic!("lowering failed: {e:#?}"));
    compile(&m, &Entry::Main)
}

/// Lowers `src` as `emela build` does for this target and compiles it to C. What waits needs this.
pub fn to_c_built(src: &str) -> Result<COutput, Vec<CError>> {
    let m = support::try_lower_for(&[("main.emel", src)], Roots::Exported, "c", true)
        .unwrap_or_else(|e| panic!("lowering failed: {e:#?}"));
    compile(&m, &Entry::Main)
}

/// Lowers `src` with the Core IR passes off, runs the fusion laws in `laws`, and compiles to C.
///
/// This is how a test applies one law without turning the whole pipeline on: lowering runs with
/// the passes off, the requested law rewrites the module, and the backend sees only that law's
/// output.
pub fn to_c_with_laws(
    src: &str,
    laws: emela_core::opt::fusion::Laws,
) -> Result<COutput, Vec<CError>> {
    let mut m = support::try_lower_off(&[("main.emel", src)], Roots::Exported)
        .unwrap_or_else(|e| panic!("lowering failed: {e:#?}"));
    let mut stats = emela_core::opt::Stats::default();
    emela_core::opt::fusion::run(
        &mut m,
        &emela_core::opt::CoreFns::default(),
        laws,
        &mut stats,
    );
    compile(&m, &Entry::Main)
}

/// The C compiler (`EMELA_CC` or `cc`) and what it prints for `--version`, or `None` if it cannot
/// be started.
fn cc_and_version() -> Option<&'static (String, String)> {
    static CC: OnceLock<Option<(String, String)>> = OnceLock::new();
    CC.get_or_init(|| {
        let cc = std::env::var("EMELA_CC")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "cc".to_owned());
        match Command::new(&cc).arg("--version").output() {
            Ok(o) if o.status.success() => {
                Some((cc, String::from_utf8_lossy(&o.stdout).into_owned()))
            }
            _ => {
                eprintln!("skipping: cannot start the C compiler `{cc}` (set EMELA_CC)");
                None
            }
        }
    })
    .as_ref()
}

/// The C compiler (`EMELA_CC` or `cc`), or `None` if it cannot be started.
pub fn cc() -> Option<&'static str> {
    cc_and_version().map(|(cc, _)| cc.as_str())
}

/// A file in a cache that the test processes share, named by `stem`, a hash of the C compiler,
/// its version and `key`, and `extension`. nextest runs each test in its own process, so a cache
/// inside the process would build the same file once per test. `make` writes the file to
/// the path it is given, and the file is then renamed into place: a process sees either no file
/// or a whole one, and processes that build it at once each rename a whole file.
fn cached(stem: &str, extension: &str, key: &[&str], make: impl FnOnce(&Path)) -> PathBuf {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let (cc, version) = cc_and_version().expect("checked by the caller");
    let mut hasher = DefaultHasher::new();
    (cc, version, key).hash(&mut hasher);
    let dir = out_dir("cache");
    let path = dir.join(format!("{stem}-{:016x}{extension}", hasher.finish()));
    if !path.exists() {
        let partial = dir.join(format!("{stem}-{}.partial{extension}", std::process::id()));
        make(&partial);
        std::fs::rename(&partial, &path).unwrap();
    }
    path
}

/// The sanitizer flags cc supports here: ASan and UBSan, or UBSan alone (ASan hangs on some
/// macOS setups), or none. The answer is kept in the shared cache ([`cached`]), so remove
/// `codegen-c/cache` in `CARGO_TARGET_TMPDIR` after changing the sanitizer setup without changing
/// cc.
pub fn sanitizers() -> Option<&'static str> {
    const CANDIDATES: [&str; 2] = ["-fsanitize=address,undefined", "-fsanitize=undefined"];
    static FLAGS: OnceLock<Option<&'static str>> = OnceLock::new();
    *FLAGS.get_or_init(|| {
        cc()?;
        let answer = cached("sanitizers", ".txt", &CANDIDATES, |path| {
            let found = CANDIDATES.into_iter().find(|flag| builds_with(&[flag]));
            std::fs::write(path, found.unwrap_or_default()).unwrap();
        });
        let answer = std::fs::read_to_string(answer).unwrap();
        CANDIDATES.into_iter().find(|flag| *flag == answer)
    })
}

/// Makes UBSan stop the program with a trap instead of calling a function that reports the error.
const UBSAN_TRAPS: &str = "-fsanitize-trap=undefined";

/// Whether cc supports [`UBSAN_TRAPS`] with the flags of [`sanitizers`]. GCC does from version 13
/// on. The answer is kept in the shared cache too.
fn ubsan_traps() -> bool {
    static TRAPS: OnceLock<bool> = OnceLock::new();
    *TRAPS.get_or_init(|| {
        let Some(sanitizers) = sanitizers() else {
            return false;
        };
        let flags = [sanitizers, UBSAN_TRAPS];
        let answer = cached("ubsan-traps", ".txt", &flags, |path| {
            std::fs::write(path, builds_with(&flags).to_string()).unwrap();
        });
        std::fs::read_to_string(answer).unwrap() == "true"
    })
}

/// Whether cc builds a program with `flags`, and the program runs.
fn builds_with(flags: &[&str]) -> bool {
    let dir = out_dir(&format!("sanitizer-probe-{}", std::process::id()));
    std::fs::write(dir.join("p.c"), "int main(void) { return 0; }\n").unwrap();
    let built = Command::new(cc().expect("checked by the caller"))
        .args(flags)
        .args(["-o", "p", "p.c"])
        .current_dir(&dir)
        .output()
        .is_ok_and(|o| o.status.success());
    built
        && run_with_timeout(Command::new(dir.join("p")), Duration::from_secs(20))
            .is_some_and(|o| o.status.success())
}

/// Runs the command, killing it after `limit`.
pub fn run_with_timeout(mut command: Command, limit: Duration) -> Option<Output> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

pub fn out_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("codegen-c")
        .join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[derive(Debug)]
pub struct Run {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

/// Writes the files of the C runtime to `dir`.
pub fn write_runtime(dir: &Path) {
    for (name, contents) in RUNTIME_FILES {
        std::fs::write(dir.join(name), contents).unwrap();
    }
}

/// Writes the C files of `out` to `dir`.
pub fn write(dir: &Path, out: &COutput) {
    std::fs::write(dir.join("main.c"), &out.main).unwrap();
    write_runtime(dir);
    std::fs::write(dir.join("helper.c"), HELPER).unwrap();
    for (path, contents) in &out.bundled {
        let p = dir.join(BUNDLED_DIR).join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, contents).unwrap();
    }
}

fn shared_objects(flags: &[&str]) -> (PathBuf, PathBuf) {
    type ObjectCache = Mutex<std::collections::HashMap<Vec<String>, (PathBuf, PathBuf)>>;
    static OBJECTS: OnceLock<ObjectCache> = OnceLock::new();
    let key: Vec<_> = flags.iter().map(|flag| (*flag).to_owned()).collect();
    let mut objects = OBJECTS.get_or_init(Default::default).lock().unwrap();
    if let Some(paths) = objects.get(&key) {
        return paths.clone();
    }

    // The objects are kept in the cache the processes share ([`cached`]), keyed by the sources,
    // as nextest runs each test in its own process. The sources are written to a directory per
    // process, so that no process reads a source another is still writing.
    let dir = out_dir(&format!("shared-sources-{}", std::process::id()));
    write_runtime(&dir);
    std::fs::write(dir.join("helper.c"), HELPER).unwrap();
    let cc = cc().expect("checked by the caller");
    const BASE: [&str; 5] = ["-std=c11", "-fno-strict-aliasing", "-pthread", "-I.", "-c"];
    let compile_object = |source: &str, stem: &str, contents: &[&str]| {
        let mut cache_key = vec![source];
        cache_key.extend(contents);
        cache_key.extend(RUNTIME_FILES.map(|(_, text)| text));
        cache_key.extend(BASE);
        cache_key.extend(flags);
        cached(stem, ".o", &cache_key, |path| {
            let output = Command::new(cc)
                .args(BASE)
                .args(flags)
                .arg(source)
                .arg("-o")
                .arg(path)
                .current_dir(&dir)
                .output()
                .expect("cannot start cc");
            assert!(
                output.status.success(),
                "cc failed to compile shared {source}:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
        })
    };
    let paths = (
        compile_object(RUNTIME_C_FILE, "runtime", &[]),
        compile_object("helper.c", "helper", &[HELPER]),
    );
    objects.insert(key, paths.clone());
    paths
}

/// Builds `out` in `dir` with `flags` and runs it with the leak check on.
///
/// With the sanitizers, UBSan traps if cc supports that ([`UBSAN_TRAPS`]). The calls that report
/// errors make up most of the code of such a build, and GCC takes half as long again or more with
/// them. The slots of objects are then read and written in functions (`EM_SLOT_CALLS`), so that cc
/// compiles the tests of an access once and not at every access. Neither says what is wrong and
/// where, so a program that a signal stops is built again without them, for its stderr.
pub fn build_and_run(dir: &Path, out: &COutput, flags: &[&str]) -> Run {
    let sanitized = flags.iter().any(|flag| flag.starts_with("-fsanitize="));
    if !(sanitized && ubsan_traps()) {
        return build_and_run_with(dir, out, flags);
    }
    let quick = [flags, &[UBSAN_TRAPS, "-DEM_SLOT_CALLS"]].concat();
    let run = build_and_run_with(dir, out, &quick);
    if run.code != SIGNALED {
        return run;
    }
    // The first run failed, even if this one does not.
    Run {
        code: SIGNALED,
        ..build_and_run_with(dir, out, flags)
    }
}

/// [`Run::code`] of a program that a signal stopped.
const SIGNALED: i32 = -1;

fn build_and_run_with(dir: &Path, out: &COutput, flags: &[&str]) -> Run {
    let cc = cc().expect("checked by the caller");
    write(dir, out);
    let (runtime_object, helper_object) = shared_objects(flags);
    let mut sources = vec!["main.c".to_owned()];
    for (path, _) in &out.bundled {
        sources.push(format!("{BUNDLED_DIR}/{path}"));
    }
    sources.extend(out.host_files.iter().cloned());
    let built = Command::new(cc)
        .args([
            "-std=c11",
            "-fno-strict-aliasing",
            "-pthread",
            "-I.",
            "-o",
            "main",
        ])
        .args(flags)
        .args(&sources)
        .arg(&runtime_object)
        .arg(&helper_object)
        .arg("-lm")
        .current_dir(dir)
        .output()
        .expect("cannot start cc");
    assert!(
        built.status.success(),
        "cc failed:\n{}\n{}",
        String::from_utf8_lossy(&built.stderr),
        out.main
    );
    // The leak check of the runtime finds the leaks. In the optimised builds ([`LONG_RUNS`]) ASan
    // does not look for a variable used after its function has returned: for that, a function with
    // a variable in memory takes a frame from a pool at every call, which was 80% of the run of
    // `list_costs` with GCC 13. The other builds look for it where that is the default of ASan.
    let asan_options = if flags.contains(&"-O0") {
        "detect_leaks=0"
    } else {
        "detect_leaks=0:detect_stack_use_after_return=0"
    };
    let mut command = Command::new(dir.join("main"));
    command
        .env("EMELA_LEAK_CHECK", "1")
        .env("ASAN_OPTIONS", asan_options)
        // macOS fills freed and new memory, so that reading it shows.
        .env("MallocScribble", "1")
        .env("MallocPreScribble", "1")
        .current_dir(dir);
    let ran = run_with_timeout(command, Duration::from_secs(120)).expect("the program timed out");
    Run {
        stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&ran.stderr).into_owned(),
        code: ran.status.code().unwrap_or(SIGNALED),
    }
}

/// Compiles `src` to C and runs it as [`run_c`] does. `None` without a C compiler.
pub fn run(name: &str, src: &str) -> Option<Run> {
    cc()?;
    Some(run_c(name, &compiled(src)))
}

/// Compiles `src` to C and runs it with the sanitizers only, or plainly when cc supports none of
/// them. For a program that another test builds plainly. `None` without a C compiler.
pub fn run_sanitized(name: &str, src: &str) -> Option<Run> {
    cc()?;
    let out = compiled(src);
    Some(sanitized_run(name, &out).unwrap_or_else(|| plain_run(name, &out)))
}

/// Runs `out` once plainly and once with ASan and UBSan when cc supports them. The outputs must
/// agree. The sanitized build is not optimised, so when `EMELA_CC_ARGS` turns the optimisations of the
/// plain one off too, the plain one is the same code with fewer checks: it is left out.
pub fn run_c(name: &str, out: &COutput) -> Run {
    let Some(checked) = sanitized_run(name, out) else {
        return plain_run(name, out);
    };
    let level = |flag: &&String| flag.starts_with("-O");
    if plain_flags().iter().rfind(level).unwrap() == "-O0" {
        return checked;
    }
    let plain = plain_run(name, out);
    assert_eq!(
        (&plain.stdout, &plain.stderr, plain.code),
        (&checked.stdout, &checked.stderr, checked.code),
        "the sanitized build of {name} behaves differently"
    );
    plain
}

fn compiled(src: &str) -> COutput {
    to_c_built(src).unwrap_or_else(|e| panic!("C compilation failed: {e:#?}"))
}

/// Builds `out` without the sanitizers and runs it.
fn plain_run(name: &str, out: &COutput) -> Run {
    let flags = plain_flags();
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    build_and_run(&out_dir(name), out, &flags)
}

/// The flags of the builds without the sanitizers. Appends the ones from `EMELA_CC_ARGS` (split on
/// whitespace, matching `[target.native.cc]`) so PR CI's `-O0` applies here too.
fn plain_flags() -> Vec<String> {
    let mut flags = vec!["-O1".to_owned()];
    if let Ok(extra) = std::env::var("EMELA_CC_ARGS") {
        flags.extend(extra.split_ascii_whitespace().map(str::to_owned));
    }
    flags
}

/// The programs that work on lists of a million elements, and so run for longer than cc takes to
/// build them.
const LONG_RUNS: &[&str] = &["list_costs"];

/// Builds `out` with ASan and UBSan and runs it, or `None` when cc supports neither. This build
/// also stops at an element that is read or written without a test where the compiler was wrong to
/// leave it out (`EM_CHECK_ARRAYS`): a write into an array that something else holds is no error
/// for the sanitizers.
///
/// The build is optimised only for [`LONG_RUNS`]: the other programs run for milliseconds, so the
/// time of cc counts.
fn sanitized_run(name: &str, out: &COutput) -> Option<Run> {
    let flag = sanitizers()?;
    let flags = [
        if LONG_RUNS.contains(&name) {
            "-O1"
        } else {
            "-O0"
        },
        flag,
        "-fno-sanitize-recover=all",
        "-DEM_CHECK_ARRAYS",
    ];
    Some(build_and_run(&out_dir(&format!("{name}-san")), out, &flags))
}
