#!/usr/bin/env bash
# Sums up the jobs of ci.yml for `ci-ok`, the one check branch protection requires. Fails unless
# every job that the change needs succeeded. scripts/ci/test.sh tests it.
#
# Reads EVENT (the event name) and NEEDS (the `needs` context of the job as JSON).
#
# A skipped job passes only when the change does not need it: a condition in ci.yml that is wrong,
# or an output that got lost, skips jobs too.
set -euo pipefail

jq -r 'to_entries[] | "\(.key): \(.value.result) \(.value.outputs // {} | tojson)"' <<< "$NEEDS"

failed=0
bad() {
  echo "::error::$*"
  failed=1
}
result() { jq -r --arg job "$1" '.[$job].result // "missing"' <<< "$NEEDS"; }
output() { jq -r --arg job "$1" --arg name "$2" '.[$job].outputs[$name] // ""' <<< "$NEEDS"; }
needs() {
  local job
  for job in "$@"; do
    [ "$(result "$job")" = success ] || bad "$job is needed, but its result is: $(result "$job")"
  done
}

# The passing results are listed, not the failing ones: a job that no runner picked up ends as
# `abandoned`, neither `failure` nor `cancelled`.
for job in $(jq -r 'keys[]' <<< "$NEEDS"); do
  case "$(result "$job")" in
    success | skipped) ;;
    *) bad "$job: $(result "$job")" ;;
  esac
done

needs changes scripts build
for name in code library spec nix; do
  case "$(output changes "$name")" in
    true | false) ;;
    *) bad "changes did not say whether the change needs: $name" ;;
  esac
done

[ "$(output changes spec)" != true ] || needs spec
[ "$(output changes nix)" != true ] || needs nix

if [ "$(output changes code)" = true ]; then
  library="$(output changes library)"
  needs lint
  case "$(output build compiler)" in
    built)
      if [ "$library" = true ]; then needs platforms-late; else needs platforms; fi
      # A push to main only builds.
      [ "$EVENT" = push ] || needs rust emela
      ;;
    # The compiler of the base commit: the laws and the examples are what checks the change.
    base)
      if [ "$library" != true ] || [ "$EVENT" != pull_request ]; then
        bad "the compiler of the base commit cannot check this change"
      fi
      needs emela
      ;;
    *) bad "build did not say which compiler it has" ;;
  esac
fi

exit "$failed"
