#!/usr/bin/env bash
# Waits for the required checks of a pull request a workflow opened, then adds it to the merge
# queue.
#
#   scripts/ci/enqueue.sh <pull request URL> <head commit>
#
# Reads REPO and GH_TOKEN. The token must be the App's: checks do not run on a pull request opened
# with GITHUB_TOKEN.
#
# It uses the `enqueuePullRequest` mutation ("Merge when ready"). `gh pr merge` cannot be used: on a
# branch that requires the merge queue it always enables auto-merge, which the repository does not
# allow. `expectedHeadOid` makes the queue refuse a commit pushed after the given one.
set -euo pipefail

target="${1:?usage: scripts/ci/enqueue.sh <pull request URL> <head commit>}"
head_oid="${2:?usage: scripts/ci/enqueue.sh <pull request URL> <head commit>}"

sleep 20
for _ in $(seq 120); do
  buckets="$(gh pr checks "$target" --repo "$REPO" --required --json bucket \
    --jq '[.[].bucket] | unique | join(" ")' 2>/dev/null || true)"
  case " $buckets " in
    *" fail "* | *" cancel "*) echo "::error::a required check failed: $buckets"; exit 1 ;;
    "  " | *" pending "*) ;;
    *)
      id="$(gh pr view "$target" --repo "$REPO" --json id --jq .id)"
      # shellcheck disable=SC2016 # GraphQL variables, not shell ones
      gh api graphql -f id="$id" -f oid="$head_oid" -f query='
        mutation($id: ID!, $oid: GitObjectID!) {
          enqueuePullRequest(input: {pullRequestId: $id, expectedHeadOid: $oid}) {
            mergeQueueEntry { state }
          }
        }'
      exit 0
      ;;
  esac
  sleep 15
done
echo "::error::the required checks did not finish in 30 minutes"
exit 1
