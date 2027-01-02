#!/usr/bin/env python3
"""Collect the licenses of the third-party code in what emela releases.

A binary contains the code of its crates, the Rust standard library and the files the compiler
embeds. Most of their licenses ask for a copyright notice in every copy. This writes two files
for the directory that is packed into a release:

    THIRD-PARTY-LICENSES.txt         the crates, and the license texts they ask for
    COPYRIGHT-RUST-LIBRARY.html      the notice of the standard library, from the Rust toolchain

The crates are those that Cargo builds into the package for the target. Where a crate
offers a choice of licenses, the first one of `ACCEPTED` that it offers is taken. A crate under
Apache-2.0 needs only the text of that license, which is the LICENSE of emela, its own NOTICE or
COPYRIGHT file, and the license files in its subdirectories, which are for code it includes. For the
other crates, every license file of the crate is copied. The crates of this repository are not
listed, but the license files of what they embed, such as the Unicode data, are copied.

It fails for a crate that offers no license of `ACCEPTED`, and for one not under Apache-2.0 that has
no license file. CI runs --check, so that such a crate is found before a release.

    scripts/third-party-licenses.py --package emela-cli --target x86_64-pc-windows-msvc --out DIR
    scripts/third-party-licenses.py --check      collect for every release, and write nothing
"""

import argparse
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# The licenses that the released files may be under, the preferred one first. Before adding one,
# check what it asks for: a notice is what this script provides.
ACCEPTED = [
    "Apache-2.0",
    "MIT",
    "ISC",
    "BSD-3-Clause",
    "Zlib",
    "Unicode-3.0",
    "CDLA-Permissive-2.0",
]

# What the release workflows build (release-plz.yml, prerelease.yml).
RELEASES = [
    ("emela-cli", "x86_64-unknown-linux-gnu"),
    ("emela-cli", "aarch64-apple-darwin"),
    ("emela-cli", "x86_64-pc-windows-msvc"),
    ("emela-playground", "wasm32-unknown-unknown"),
]

LICENSE_FILE = re.compile(r"(un)?licen[cs]e|copying|copyright|notice", re.IGNORECASE)
NOTICE_FILE = re.compile(r"copyright|notice", re.IGNORECASE)
# Code that is named after licenses, such as `license.rs`.
SOURCE = {".rs", ".snap", ".emel"}
RULE = "=" * 80


def choose(expression):
    """The licenses to follow for an SPDX expression, or None when `ACCEPTED` does not cover it or it
    is malformed."""
    # Older crates write `MIT/Apache-2.0` for a choice.
    tokens = re.findall(r"[()]|[^\s()]+", expression.replace("/", " OR "))

    def take(expected=None):
        if not tokens or expected not in (None, tokens[0]):
            raise ValueError(expression)
        return tokens.pop(0)

    def name():
        token = take()
        if token in ("(", ")", "AND", "OR", "WITH"):
            raise ValueError(expression)
        return token

    def either():
        best = both()
        while tokens and tokens[0] == "OR":
            take()
            other = both()
            if other is not None and (best is None or rank(other) < rank(best)):
                best = other
        return best

    def both():
        found = single()
        while tokens and tokens[0] == "AND":
            take()
            other = single()
            found = None if found is None or other is None else found | other
        return found

    def single():
        if tokens and tokens[0] == "(":
            take()
            found = either()
            take(")")
            return found
        token = name()
        if tokens and tokens[0] == "WITH":
            take()
            token = f"{token} WITH {name()}"
        return {token} if token in ACCEPTED else None

    def rank(licenses):
        return max(ACCEPTED.index(license) for license in licenses), len(licenses)

    try:
        found = either()
    except ValueError:
        return None
    return None if tokens else found


def output(*command):
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout.decode()


def linked(package, target):
    """The packages whose code is in `package` built for `target`."""
    # `cargo metadata` knows the files of every crate, but its graph also has optional crates that
    # the build leaves out. `cargo tree` has only what is built. A procedural macro runs in the
    # compiler and is not part of the binary.
    tree = output(
        "cargo", "tree", "--locked", "--package", package, "--target", target,
        "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}",
    )
    found = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1"))
    packages = [p for p in metadata["packages"] if (p["name"], f"v{p['version']}") in found]
    if len(packages) != len(found):
        sys.exit(f"error: cargo metadata does not have every crate of {package} for {target}")
    return sorted(packages, key=lambda p: (p["name"], p["version"]))


def license_files(directory):
    """The license files of a crate, with those of the code it includes in directories below."""
    files = (
        path
        for path in directory.rglob("*")
        if LICENSE_FILE.match(path.name) and path.suffix not in SOURCE and path.is_file()
    )
    # Paths compare without regard to case on Windows only.
    return sorted(files, key=lambda path: path.relative_to(directory).as_posix())


def collect(package, target):
    """The text of THIRD-PARTY-LICENSES.txt, and the problems that keep it from being complete."""
    crates, texts, problems = [], {}, []
    for crate in linked(package, target):
        name = f"{crate['name']} {crate['version']}"
        directory = Path(crate["manifest_path"]).parent
        files = license_files(directory)
        if crate["source"] is not None:
            licenses = choose(crate["license"] or "")
            if licenses is None:
                problems.append(f"{name}: no accepted license in {crate['license']!r}")
                continue
            if licenses == {"Apache-2.0"}:
                files = [f for f in files if NOTICE_FILE.match(f.name) or f.parent != directory]
            elif not files:
                problems.append(f"{name}: {crate['license']}, but the crate has no license file")
                continue
            used = " AND ".join(sorted(licenses, key=ACCEPTED.index))
            crates.append(f"{name}  {used}\n    {crate['repository'] or 'https://crates.io/crates/' + crate['name']}")
        for file in files:
            text = "\n".join(file.read_text(encoding="utf-8").strip("\n").splitlines())
            texts.setdefault(text, []).append(f"{name}: {file.relative_to(directory).as_posix()}")
    parts = [
        "Third-party code in this release of emela, and its licenses.\n\n"
        "For the crates listed with Apache-2.0, the license is the one in the file LICENSE. The\n"
        "texts for the others, and the notices of the crates that have one, follow the list. The\n"
        "notice of the Rust standard library is in COPYRIGHT-RUST-LIBRARY.html.",
        "\n".join(crates),
    ]
    for text, sources in texts.items():
        parts.append(f"{RULE}\n" + "\n".join(sources) + f"\n{RULE}\n\n{text}")
    return "\n\n".join(parts) + "\n", problems


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--package")
    parser.add_argument("--target")
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    if not args.check and not (args.package and args.target and args.out):
        parser.error("give --check, or --package, --target and --out")

    problems = []
    for package, target in RELEASES if args.check else [(args.package, args.target)]:
        text, found = collect(package, target)
        problems += [f"{package} for {target}: {problem}" for problem in found]

    # The toolchain that builds the release, since its standard library is what gets linked.
    sysroot = Path(output("rustc", "--print", "sysroot").strip())
    library = sysroot / "share/doc/rust/COPYRIGHT-library.html"
    if not library.is_file():
        problems.append(f"the Rust toolchain has no {library}")

    if problems:
        print("\n".join(f"error: {problem}" for problem in problems), file=sys.stderr)
        return 1
    if not args.check:
        args.out.mkdir(parents=True, exist_ok=True)
        with open(args.out / "THIRD-PARTY-LICENSES.txt", "w", encoding="utf-8", newline="\n") as file:
            file.write(text)
        shutil.copyfile(library, args.out / "COPYRIGHT-RUST-LIBRARY.html")
    return 0


if __name__ == "__main__":
    sys.exit(main())
