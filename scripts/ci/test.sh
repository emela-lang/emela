#!/usr/bin/env bash
# Tests the scripts that decide what CI runs and whether it passed: changes.sh, base-compiler.sh and
# ok.sh. The job `scripts` of ci.yml runs it. Needs git and jq; uses no network.
set -euo pipefail

scripts="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

# expect <case> <wanted> <actual>
expect() {
  if [ "$2" != "$3" ]; then
    printf 'FAILED %s\n  expected: %s\n  actual:   %s\n' "$1" "$2" "$3"
    failures=$((failures + 1))
  fi
}

### changes.sh

repo="$tmp/repo"
lib=crates/emela-core/lib
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=ci GIT_AUTHOR_EMAIL=ci@localhost GIT_COMMITTER_NAME=ci GIT_COMMITTER_EMAIL=ci@localhost
git init -q -b main "$repo"
cd "$repo"
mkdir -p $lib/core $lib/std tests/laws/src docs spec crates/emela-core/src examples/a .github/workflows
for file in $lib/core/list.emel $lib/core/option.emel $lib/std/console.emel $lib/std/console.mjs \
  $lib/std/clock.c $lib/README.md tests/laws/src/list.emel tests/laws/Pome.lock docs/a.md docs/a.svg \
  spec/a.md crates/emela-core/src/sources.rs examples/a/main.emel .github/workflows/ci.yml \
  flake.nix README.md Cargo.lock; do
  printf 'the contents of %s\nare long enough\nto be found again\nwhen it moves\n' "$file" > "$file"
done
git add . && git commit -qm base
git clone -q --bare . "$tmp/origin.git" && git remote add origin "$tmp/origin.git"

# changes <event> <command>: the flags that are true after the command, for the merge of its result.
changes() {
  git checkout -q -B change main
  eval "$2"
  git add -A && git commit -q --allow-empty -m change
  git checkout -q --detach main && git merge -q --no-ff -m merge change
  : > "$tmp/out"
  if ! EVENT="$1" QUEUE_BASE="$(git rev-parse main)" GITHUB_OUTPUT="$tmp/out" \
    "$scripts/changes.sh" > "$tmp/log" 2>&1; then
    echo "it failed: $(cat "$tmp/log")"
    return
  fi
  if [ "$1" != push ]; then
    grep -qx "base=$(git rev-parse main)" "$tmp/out" || echo "wrong base"
  fi
  grep '=true$' "$tmp/out" | cut -d= -f1 | paste -sd' ' - || true
}
edit() { for file in "$@"; do echo more >> "$file"; done; }

while IFS='|' read -r want event command; do
  expect "changes.sh, $event: $command" "$want" "$(changes "$event" "$command")"
done << TABLE
code library grammar|pull_request|edit $lib/core/list.emel
code library grammar|pull_request|edit $lib/core/list.emel $lib/std/console.emel tests/laws/src/list.emel
code library grammar|pull_request|edit tests/laws/src/list.emel
code library|pull_request|edit tests/laws/Pome.lock
code library grammar|pull_request|echo x > tests/laws/src/new.emel
code library grammar|pull_request|git rm -q tests/laws/src/list.emel
code library grammar|pull_request|edit $lib/core/list.emel $lib/README.md docs/a.md docs/a.svg
code library spec grammar|pull_request|edit $lib/core/list.emel spec/a.md
code grammar|pull_request|echo x > $lib/std/new.emel
code grammar|pull_request|echo x > $lib/std/new.emel; edit $lib/core/list.emel
code grammar|pull_request|git rm -q $lib/core/list.emel
code grammar|pull_request|git mv $lib/core/list.emel $lib/core/array.emel
code grammar|pull_request|git mv $lib/core/list.emel tests/laws/src/moved.emel
code grammar|pull_request|git mv tests/laws/src/list.emel $lib/core/moved.emel
code grammar|pull_request|git update-index --chmod=+x $lib/core/list.emel; chmod +x $lib/core/list.emel
code grammar|pull_request|ln -sf option.emel $lib/core/list.emel
code|pull_request|edit $lib/std/console.mjs
code|pull_request|edit $lib/std/clock.c
code grammar|pull_request|edit $lib/std/console.emel $lib/std/console.mjs
code grammar|pull_request|edit $lib/core/list.emel crates/emela-core/src/sources.rs
code grammar|pull_request|edit $lib/core/list.emel .github/workflows/ci.yml
code grammar|pull_request|edit $lib/core/list.emel Cargo.lock
code grammar nix|pull_request|edit $lib/core/list.emel flake.nix
code grammar|pull_request|edit tests/laws/src/list.emel examples/a/main.emel
code grammar|pull_request|edit $lib/core/list.emel; echo x > unknown
code|pull_request|echo x > tests/laws/src/é.emel
code|pull_request|git mv crates/emela-core/src/sources.rs docs/sources.md
code grammar|pull_request|git mv $lib/core/list.emel docs/list.md
code|pull_request|mkdir many; for i in \$(seq 3000); do echo > many/a-long-name-for-a-file-\$i; done; edit README.md
|pull_request|edit docs/a.md README.md tests/laws/README.md
spec|pull_request|edit spec/a.md
spec|pull_request|mkdir -p scripts; echo x > scripts/spec.cmd
code spec|pull_request|echo x > mise.toml
code spec|pull_request|echo x > .github/workflows/ci-spec.yml
nix|pull_request|edit flake.nix
code|pull_request|:
code grammar|merge_group|edit $lib/core/list.emel
code grammar|merge_group|edit tests/laws/src/list.emel
|merge_group|edit docs/a.md
code|push|edit $lib/core/list.emel
code|push|edit docs/a.md
TABLE

### base-compiler.sh

# `gh` answers from the files of the case: runs.json, and artifacts-<run>.json.
mkdir "$tmp/bin" "$tmp/api"
cat > "$tmp/bin/gh" << 'STUB'
#!/usr/bin/env bash
case "$2" in
  *"/workflows/ci.yml/runs?"*) cat "$API/runs.json" ;;
  */artifacts\?*) id="${2#*/runs/}"; cat "$API/artifacts-${id%%/*}.json" ;;
  *) exit 1 ;;
esac
STUB
chmod +x "$tmp/bin/gh"
commit=1111111111111111111111111111111111111111
other=2222222222222222222222222222222222222222

run() { # run <id> [<jq change>]
  jq -n --argjson id "$1" --arg commit $commit '{id: $id, event: "push", head_branch: "main",
    head_sha: $commit, path: ".github/workflows/ci.yml", repository: {full_name: "o/r"},
    head_repository: {full_name: "o/r"}}' | jq -c "${2:-.}"
}
artifact='{"artifacts":[{"name":"emela-linux","expired":false}]}'
find_run() { # find_run <runs, one per line> [<artifacts of run 7>]
  rm -f "$tmp"/api/*
  jq -s '{workflow_runs: .}' <<< "$1" > "$tmp/api/runs.json"
  echo "${2-$artifact}" > "$tmp/api/artifacts-7.json"
  echo "$artifact" > "$tmp/api/artifacts-8.json"
  : > "$tmp/out"
  API="$tmp/api" PATH="$tmp/bin:$PATH" GITHUB_REPOSITORY=o/r GITHUB_OUTPUT="$tmp/out" \
    "$scripts/base-compiler.sh" find "${3-$commit}" > /dev/null 2>&1 || echo "it failed"
  cat "$tmp/out"
}
expect "find: the push of the commit" run=7 "$(find_run "$(run 7)")"
expect "find: no run" run= "$(find_run "")"
expect "find: a pull request" run= "$(find_run "$(run 7 '.event = "pull_request"')")"
expect "find: another branch" run= "$(find_run "$(run 7 '.head_branch = "topic"')")"
expect "find: another commit" run= "$(find_run "$(run 7 ".head_sha = \"$other\"")")"
expect "find: another workflow" run= "$(find_run "$(run 7 '.path = ".github/workflows/bench.yml"')")"
expect "find: a fork" run= "$(find_run "$(run 7 '.head_repository.full_name = "x/r"')")"
expect "find: a deleted fork" run= "$(find_run "$(run 7 '.head_repository = null')")"
expect "find: no artifact" run= "$(find_run "$(run 7)" '{"artifacts":[]}')"
expect "find: an expired artifact" run= \
  "$(find_run "$(run 7)" '{"artifacts":[{"name":"emela-linux","expired":true}]}')"
expect "find: another artifact" run= \
  "$(find_run "$(run 7)" '{"artifacts":[{"name":"tests-linux","expired":false}]}')"
expect "find: an answer that is not JSON" run= "$(find_run "$(run 7)" 'oops')"
expect "find: the second run has it" run=8 "$(find_run "$(run 7; run 8)" '{"artifacts":[]}')"
expect "find: not a commit" run= "$(find_run "$(run 7)" "$artifact" main)"

accepts() { # accepts: whether `check` takes $tmp/emela
  if "$scripts/base-compiler.sh" check "$tmp/emela" $commit /lib > /dev/null 2>&1; then echo yes; else echo no; fi
}
check() { # check <its version> <the lib_dir that it reports, as JSON> <the exit code of doctor>
  cat > "$tmp/emela" << STUB
#!/bin/sh
if [ "\$1" = --version ]; then echo 'emela $1'; exit; fi
echo '{"lib_dir": $2}'
exit $3
STUB
  accepts
}
expect "check: reads the directory" yes "$(check 0.1.0+1111111 '"/lib"' 0)"
expect "check: a build after a release" yes "$(check 0.1.1-dev+1111111 '"/lib"' 0)"
expect "check: a tool is missing" yes "$(check 0.1.0+1111111 '"/lib"' 1)"
expect "check: ignores the variable" no "$(check 0.1.0+1111111 null 0)"
expect "check: another commit" no "$(check 0.1.0+2222222 '"/lib"' 0)"
expect "check: does not name its commit" no "$(check 0.1.0 '"/lib"' 0)"
expect "check: names no commit" no "$(check 0.1.0+ '"/lib"' 0)"
echo 'not a program' > "$tmp/emela"
expect "check: does not run" no "$(accepts)"

### ok.sh

# ok <event> <flags of `changes` that are true> <compiler> <job=result>...: the jobs not given
# are skipped.
ok() {
  local event="$1" flags="$2" compiler="$3" needs
  shift 3
  needs="$(jq -cn --arg flags "$flags" --arg compiler "$compiler" --args '
    ($flags | split(" ")) as $true
    | reduce ("changes", "scripts", "lint", "platforms", "build", "platforms-late", "rust", "emela", "spec", "nix")
        as $job ({}; .[$job] = {result: "skipped", outputs: {}})
    | reduce ("code", "library", "spec", "grammar", "nix") as $flag
        (.; .changes.outputs[$flag] = ($flag | IN($true[]) | tostring))
    | .build.outputs.compiler = $compiler | .scripts.result = "success"
    | reduce ($ARGS.positional[] | split("=")) as [$job, $result] (.; .[$job].result = $result)
  ' "$@")"
  if EVENT="$event" NEEDS="$needs" "$scripts/ok.sh" > /dev/null; then echo passes; else echo fails; fi
}

while IFS='|' read -r want event flags compiler results; do
  # shellcheck disable=SC2086 # one argument per job
  expect "ok.sh, $event, $flags, $compiler: $results" "$want" "$(ok "$event" "$flags" "$compiler" $results)"
done << 'TABLE'
passes|pull_request|code|built|changes=success build=success lint=success platforms=success rust=success emela=success
passes|merge_group|code|built|changes=success build=success lint=success platforms=success rust=success emela=success
passes|push|code|built|changes=success build=success lint=success platforms=success
passes|pull_request|||changes=success build=success
passes|pull_request|spec nix||changes=success build=success spec=success nix=success
passes|pull_request|code library grammar|base|changes=success build=success lint=success emela=success
passes|pull_request|code library grammar|built|changes=success build=success lint=success platforms-late=success rust=success emela=success
fails|pull_request|||
fails|pull_request|||changes=success
fails|pull_request|||build=success
fails|pull_request|||changes=failure build=success
fails|pull_request|||changes=success build=cancelled
fails|pull_request|||changes=success build=success scripts=failure
fails|pull_request|||changes=success build=success scripts=skipped
fails|pull_request|spec||changes=success build=success
fails|pull_request|nix||changes=success build=success nix=failure
fails|pull_request|code||changes=success build=success
fails|pull_request|code|built|changes=success build=success
fails|pull_request|code||changes=success build=success lint=success platforms=success rust=success emela=success
fails|pull_request|code|built|changes=success build=success platforms=success rust=success emela=success
fails|pull_request|code|built|changes=success build=success lint=success rust=success emela=success
fails|pull_request|code|built|changes=success build=success lint=success platforms=success emela=success
fails|pull_request|code|built|changes=success build=success lint=success platforms=success rust=success
fails|pull_request|code|built|changes=success build=success lint=success platforms=success rust=abandoned emela=success
fails|merge_group|code|built|changes=success build=success lint=success platforms=success
fails|pull_request|code library|base|changes=success build=success lint=success
fails|pull_request|code library|base|changes=success build=success emela=success
fails|pull_request|code library|base|changes=success build=success lint=success emela=failure
fails|pull_request|code library|base|changes=success build=success lint=success emela=cancelled
fails|pull_request|code library||changes=success build=success lint=success emela=success
fails|pull_request|code library|built|changes=success build=success lint=success rust=success emela=success
fails|pull_request|code library|built|changes=success build=success lint=success platforms-late=success emela=success
fails|pull_request|code|base|changes=success build=success lint=success platforms=success emela=success
fails|merge_group|code library|base|changes=success build=success lint=success emela=success
TABLE
lost='{"scripts":{"result":"success"},"changes":{"result":"success","outputs":{}},"build":{"result":"success","outputs":{}}}'
expect "ok.sh: the outputs of changes got lost" fails \
  "$(if EVENT=pull_request NEEDS="$lost" "$scripts/ok.sh" > /dev/null; then echo passes; else echo fails; fi)"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "every case passed"
