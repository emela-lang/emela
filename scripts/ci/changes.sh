#!/usr/bin/env bash
# Decides which groups of CI jobs a change needs, and writes `code`, `library`, `spec`, `grammar`
# and `nix` (each `true` or `false`) and `base` to $GITHUB_OUTPUT. scripts/ci/test.sh tests it.
#
# `library` says that a pull request changes nothing but the contents of the Emela sources of core
# and std, the laws and documentation, so a compiler built from the commit `base` can check it
# (`EMELA_LIB_DIR`, `[cmd.lib-dir]`). It is a case of `code`.
#
# Reads EVENT (the event name) and, for `merge_group`, QUEUE_BASE (the base commit of the group).
# A push to main only refills the caches (ci.yml), which the jobs behind `code` hold.
set -euo pipefail

out="${GITHUB_OUTPUT:-/dev/stdout}"

case "$EVENT" in
  # The checkout is the merge commit: its first parent is the base branch.
  pull_request) base=HEAD^1 ;;
  merge_group)
    git fetch --depth=1 origin "$QUEUE_BASE"
    base="$QUEUE_BASE"
    ;;
  *)
    printf 'code=true\nlibrary=false\nspec=false\ngrammar=false\nnix=false\n' >> "$out"
    exit 0
    ;;
esac

# Without renames, a file that moved is listed at its old path too.
changed="$(git diff --no-renames --name-only "$base" HEAD)"

# Writes `<name>=true` when a changed file matches the pattern (or, with -v, when one does not).
# grep reads a here-string, not a pipe: it stops at the first match, and with `pipefail` a writer
# that is cut off would count as no match.
flag() {
  local name="$1" invert="" pattern
  shift
  if [ "$1" = -v ]; then invert=v; shift; fi
  pattern="$1"
  if grep -q${invert}E "$pattern" <<< "$changed"; then
    echo "$name=true" >> "$out"
  else
    echo "$name=false" >> "$out"
  fi
}

# Whether a compiler that is already built can check the change. What is not listed here cannot.
#
# Of a source of core or std, only its contents may change. The compiler holds the list of the
# modules: it would not read an added file, and so report nothing about it, and it would miss a
# deleted one. The host files (`.mjs`, `.c`) are left out because the tests in Rust check them.
# A path with unusual characters is quoted by git, so it matches nothing here.
only_library() {
  local meta path found=1
  while IFS=$'\t' read -r meta path; do
    case "$path" in
      *.md | docs/* | spec/*) ;;
      crates/emela-core/lib/*.emel)
        [[ "$meta" =~ ^:100644\ 100644\ [0-9a-f]+\ [0-9a-f]+\ M$ ]] || return 1
        found=0
        ;;
      tests/laws/*) found=0 ;;
      *) return 1 ;;
    esac
  done <<< "$(git diff --no-renames --raw --no-abbrev "$base" HEAD)"
  return "$found"
}

# Anything but the files that no build or test reads. spec/ is read only by tools/spec, which the
# `spec` job checks. The flake has its own jobs.
flag code -v '(\.md$|^spec/|^nix/|^flake\.(nix|lock)$|^docs/|^editors/|^LICENSE$|^\.github/ISSUE_TEMPLATE/|^\.github/CODEOWNERS$|^\.claude/skills/|^tools/spec/|^scripts/spec(\.cmd)?$)'
# The merge queue always builds the compiler and runs everything.
if [ "$EVENT" = pull_request ] && only_library; then
  echo "library=true" >> "$out"
else
  echo "library=false" >> "$out"
fi
echo "base=$(git rev-parse "$base")" >> "$out"
# The specification, the tool that checks it, and the compiler that builds the tool (mise.toml).
flag spec '^(spec/|tools/spec/|scripts/spec(\.cmd)?$|mise\.toml$|\.github/workflows/ci-spec\.yml$)'
# The tree-sitter grammar, its editor queries, and the Emela files it must parse.
flag grammar '^editors/(tree-sitter-emela|zed|nvim)/|\.emelx?$'
# The flake and what it packages.
flag nix '^(nix/|flake\.(nix|lock)$|rust-toolchain\.toml$)'
