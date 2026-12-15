#!/usr/bin/env bash
# Decides which groups of CI jobs a change needs, and writes `code`, `spec`, `grammar` and `nix`
# (each `true` or `false`) to $GITHUB_OUTPUT.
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
    printf 'code=true\nspec=false\ngrammar=false\nnix=false\n' >> "$out"
    exit 0
    ;;
esac

changed="$(git diff --name-only "$base" HEAD)"

# Writes `<name>=true` when a changed file matches the pattern (or, with -v, when one does not).
flag() {
  local name="$1" invert="" pattern
  shift
  if [ "$1" = -v ]; then invert=v; shift; fi
  pattern="$1"
  if echo "$changed" | grep -q${invert}E "$pattern"; then
    echo "$name=true" >> "$out"
  else
    echo "$name=false" >> "$out"
  fi
}

# Anything but the files that no build or test reads. spec/ is read only by tools/spec, which the
# `spec` job checks. The flake has its own jobs.
flag code -v '(\.md$|^spec/|^nix/|^flake\.(nix|lock)$|^docs/|^editors/|^LICENSE$|^\.github/ISSUE_TEMPLATE/|^\.github/CODEOWNERS$|^\.claude/skills/|^tools/spec/|^scripts/spec$)'
# The specification and the tool that checks it.
flag spec '^(spec/|tools/spec/|scripts/spec$)'
# The tree-sitter grammar, its editor queries, and the Emela files it must parse.
flag grammar '^editors/(tree-sitter-emela|zed|nvim)/|\.emel$'
# The flake and what it packages.
flag nix '^(nix/|flake\.(nix|lock)$|rust-toolchain\.toml$)'
