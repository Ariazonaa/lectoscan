#!/usr/bin/env bash
# Starts the Mac job of a finished run again when GitHub had no Mac for it: such a job is
# cancelled after 15 minutes in the queue, without a single step. Real failures stay as they are.
#   GITHUB_REPOSITORY=owner/repo retry-mac.sh <run id> [attempt]
# With DRY_RUN=1 it only says what it would do; the attempt is for looking at an earlier one.
set -euo pipefail

MAX_ATTEMPTS=6
repo="repos/$GITHUB_REPOSITORY"
run="$1"
attempt="${2:-$(gh api "$repo/actions/runs/$run" --jq .run_attempt)}"

leave() { echo "run $run, attempt $attempt: left alone, $1"; exit 0; }

# "failed": something really went wrong. "waited": Mac jobs that got no machine. "stopped": jobs
# cancelled for another reason, such as by a person or a newer push.
counts=$(gh api "$repo/actions/runs/$run/attempts/$attempt/jobs?per_page=100" --jq '
  def no_mac: .conclusion == "cancelled" and (.steps | length) == 0
    and (.labels | any(startswith("macos")))
    and ((.completed_at | fromdate) - (.created_at | fromdate)) >= 840;
  [ ([.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out")] | length),
    ([.jobs[] | select(no_mac)] | length),
    ([.jobs[] | select(.conclusion == "cancelled" and (no_mac | not))] | length) ] | join(" ")')
read -r failed waited stopped <<<"$counts"

[ "$failed" = 0 ] || leave "$failed failed"
[ "$stopped" = 0 ] || leave "$stopped cancelled for another reason"
[ "$waited" != 0 ] || leave "no Mac job without a machine"
[ "$attempt" -lt "$MAX_ATTEMPTS" ] || leave "already tried $attempt times"

# an older commit's run would cancel the newer one's (they share a concurrency group)
read -r ref sha <<<"$(gh api "$repo/actions/runs/$run" --jq '"\(.head_branch) \(.head_sha)"')"
now=$(gh api "$repo/commits/$ref" --jq .sha 2>/dev/null || true)
[ "$now" = "$sha" ] || leave "$ref has moved on"

if [ -n "${DRY_RUN:-}" ]; then
  echo "run $run, attempt $attempt: would start again"
else
  gh api --method POST "$repo/actions/runs/$run/rerun-failed-jobs" --silent
  echo "run $run, attempt $attempt: started again"
fi
