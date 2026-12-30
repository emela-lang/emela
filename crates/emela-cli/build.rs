//! Decides the version that `emela --version` prints.
//!
//! - A build of a release prints `emela <version>+<short hash>`.
//! - A build of a commit after the release prints `emela <next version>-dev+<short hash>`. The
//!   workspace version stays at the last release until the next one, so the next version comes from
//!   the commits since then, by the rule of release-plz (`release-plz.toml`): in 0.x a breaking
//!   commit (`feat!:`, a `BREAKING CHANGE:` footer) bumps the minor, anything else the patch.
//! - A build that cannot see the release in the history (a source archive, a Nix build, a shallow
//!   clone) prints the workspace version, with the hash if there is one.
//!
//! The hash is semver build metadata: it does not take part in comparisons of versions.
//! `[pome].emela` is compared with the workspace version, not with this one.
//!
//! Uncommitted changes are not marked: Cargo reruns this script only when the files named below
//! change, so a mark of them would go stale after an edit in another crate.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=EMELA_VERSION={}", version());
}

fn version() -> String {
    let released = env!("CARGO_PKG_VERSION");
    let Some(hash) = git(&["rev-parse", "--short=7", "HEAD"]) else {
        return released.to_owned();
    };
    // Rerun after a commit or a checkout. `--git-path` resolves the files of a linked worktree as
    // well as those of the main checkout.
    for path in ["HEAD", "logs/HEAD"] {
        if let Some(p) = git(&["rev-parse", "--git-path", path]) {
            println!("cargo:rerun-if-changed={}", PathBuf::from(p).display());
        }
    }
    match next_version(released) {
        Some(next) => format!("{next}-dev+{hash}"),
        None => format!("{released}+{hash}"),
    }
}

/// The version after `released`, or `None` when HEAD is that release or the history does not show
/// it.
fn next_version(released: &str) -> Option<String> {
    let mut parts = released.split('.').map(str::parse::<u64>);
    // A prerelease (`0.30.0-alpha.1`) does not parse, and keeps its own version.
    let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let range = format!("{}..HEAD", release_commit(released)?);
    if git(&["rev-list", "--count", &range])? == "0" {
        return None;
    }
    let breaking = git(&[
        "log",
        "-1",
        "--format=%h",
        "--extended-regexp",
        "--grep=^[a-z]+(\\([^)]*\\))?!:",
        "--grep=^BREAKING[ -]CHANGE:",
        &range,
    ])?;
    Some(match (breaking.is_empty(), major) {
        (true, _) => format!("{major}.{minor}.{}", patch + 1),
        (false, 0) => format!("0.{}.0", minor + 1),
        (false, _) => format!("{}.0.0", major + 1),
    })
}

/// The commit of the release: its tag, or in a clone without tags the commit of the release pull
/// request.
fn release_commit(released: &str) -> Option<String> {
    let tag = format!("refs/tags/v{released}^{{commit}}");
    git(&["rev-parse", "--verify", "--quiet", &tag])
        .or_else(|| {
            let subject = format!(
                "--grep=^chore: release v{}( |$)",
                released.replace('.', "\\.")
            );
            git(&["log", "-1", "--format=%H", "--extended-regexp", &subject])
        })
        .filter(|commit| !commit.is_empty())
}

/// The trimmed standard output of a successful `git` command, run in this crate's directory.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
