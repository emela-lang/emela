#!/usr/bin/env bash
# Finds and checks the `emela` binary that CI built from the base commit of a pull request, for a
# change that needs no build (`library` of scripts/ci/changes.sh). Whenever it cannot, the caller
# (ci-build.yml) builds the compiler instead. scripts/ci/test.sh tests it.
#
#   scripts/ci/base-compiler.sh find <commit>        writes `run`, the id of the run of CI that has
#                                                    the binary, to $GITHUB_OUTPUT; empty if none
#   scripts/ci/base-compiler.sh check <emela> <commit> <lib>
#                                                    fails unless the binary runs, was built from the
#                                                    commit, and reads core and std from the
#                                                    directory <lib> (absolute)
#
# `find` reads GITHUB_REPOSITORY and GH_TOKEN, which needs `actions: read`.
set -euo pipefail

# The pull request does not choose the binary: only a run of ci.yml in this repository, for a push
# to main at that very commit, counts. The runs of pull requests upload an artifact of the same
# name, built from code that nobody has reviewed; they are of another event. The query asks for the
# same, but the answer is checked, not trusted.
find_run() {
  local commit="$1" runs run found
  [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || return 1
  runs="$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs?event=push&branch=main&head_sha=$commit")" ||
    return 1
  runs="$(jq -r --arg commit "$commit" --arg repo "$GITHUB_REPOSITORY" '
    .workflow_runs[]
    | select(.event == "push" and .head_branch == "main" and .head_sha == $commit
        and .path == ".github/workflows/ci.yml"
        and .repository.full_name == $repo and .head_repository.full_name == $repo)
    | .id' <<< "$runs")" || return 1
  for run in $runs; do
    found="$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$run/artifacts?name=emela-linux")" || return 1
    if jq -e 'any(.artifacts[]; .name == "emela-linux" and .expired == false)' <<< "$found" > /dev/null; then
      echo "$run"
      return 0
    fi
  done
  return 1
}

case "${1:-}" in
  find)
    if run="$(find_run "$2")"; then
      echo "the compiler of $2 is in run $run"
    else
      run=
      echo "::notice::no compiler of the base commit $2 is kept, so this run builds it"
    fi
    echo "run=$run" >> "${GITHUB_OUTPUT:-/dev/stdout}"
    ;;
  check)
    # An artifact does not keep the executable bit.
    chmod +x "$2"
    # `emela --version` ends with the short hash of the commit it was built from.
    version="$("$2" --version)"
    echo "$version"
    hash="${version##*+}"
    if ! [[ "$hash" =~ ^[0-9a-f]{7,40}$ && "$3" == "$hash"* ]]; then
      echo "it was not built from $3" >&2
      exit 1
    fi
    # A compiler that ignored the variable would check its own core and std. `doctor` also fails
    # when a tool is missing, which does not matter here.
    report="$(EMELA_LIB_DIR="$4" "$2" doctor --format json || true)"
    jq -e --arg lib "$4" '.lib_dir == $lib' <<< "$report" > /dev/null
    ;;
  *)
    echo "usage: $0 find <commit> | check <emela> <commit> <lib>" >&2
    exit 2
    ;;
esac
